//! Whether the person is at this computer, for Gateway: it sends no push to their phones while they are at one of
//! their computers (`PUT /v1/notifications/phone-push/presence`, `nexus_workbench::phone_push`).
//!
//! The person is at this computer while it had their keyboard or mouse input in the last two minutes ([`AWAY_AFTER`])
//! and its screen is not locked ([`idle.rs`](crate::idle)). Gateway holds an `active: true` for two minutes, so it goes
//! when the person comes back and again every minute while they stay ([`REPEAT`]). An `active: false` goes once, as
//! soon as they leave. Nothing goes while they are away, or where the OS does not say (Linux).
//!
//! The check runs every 15 seconds ([`POLL`], paced by [`crate::wakeups::pace`]) while signed in. A 404 or 503 (an
//! older Gateway, or no push service there) stops the calls for an hour. A failure is logged and never shown.

use nexus_task::SpawnBoxed;
use std::time::{Duration, Instant};

use gpui_kit::App;
use nexus_client::Client;
use nexus_workbench::phone_push::{Pause, Presence};

use crate::idle::Seen;

/// How long without input before the person counts as away.
pub const AWAY_AFTER: Duration = Duration::from_secs(120);
/// How often an `active: true` goes again while the person stays: half Gateway's hold.
pub const REPEAT: Duration = Duration::from_secs(60);
/// How often the check runs while a window has the focus.
const POLL: Duration = Duration::from_secs(15);
/// How long a call may take.
const CALL_LIMIT: Duration = Duration::from_secs(20);

/// Whether the person is at this computer, from what the OS says. None where it does not say.
pub fn active(seen: Option<Seen>) -> Option<bool> {
    seen.map(|seen| seen.idle < AWAY_AFTER && !seen.locked)
}

/// [`active`] now: what the workbench asks before a push (`Host::person_active`).
pub fn person_active() -> Option<bool> {
    active(crate::idle::seen())
}

/// What Gateway last heard from this computer, for the sign-in now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Told {
    Nothing,
    Active { at: Instant },
    Away,
}

/// What to tell Gateway now, after `told`: `true` when the person came, or stayed past [`REPEAT`]; `false` when they
/// left. None for nothing.
pub fn next(told: Told, active: Option<bool>, now: Instant) -> Option<bool> {
    match (active == Some(true), told) {
        (true, Told::Active { at }) if now.saturating_duration_since(at) < REPEAT => None,
        (true, _) => Some(true),
        (false, Told::Active { .. }) => Some(false),
        (false, _) => None,
    }
}

/// What Gateway heard after `sent` was told at `now`, `delivered` or not. A `true` that failed goes again at the next
/// check. A `false` that failed does not: Gateway's hold of the last `true` ends by itself.
pub fn after(told: Told, sent: bool, delivered: bool, now: Instant) -> Told {
    match (sent, delivered) {
        (true, true) => Told::Active { at: now },
        (true, false) => told,
        (false, _) => Told::Away,
    }
}

/// Starts the check, for the life of the app. `current_client` is the app's Gateway client
/// (`gateway::current_client`).
pub fn start(current_client: fn() -> Option<Client>, cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut state = State::default();
        loop {
            let work = state.check(current_client());
            state = match crate::runtime::runtime().spawn_boxed(work).await {
                Ok(state) => state,
                Err(error) => {
                    log::debug!("the presence check stopped: {error}");
                    State::default()
                }
            };
            let wait = crate::wakeups::pace(POLL, cx);
            cx.background_executor().timer(wait).await;
        }
    })
    .detach();
}

#[derive(Default)]
struct State {
    /// The sign-in Gateway heard from (its address and key), and what it heard.
    heard: Option<(String, Option<String>, Told)>,
    /// This computer's id, once read from the Code store.
    computer: Option<String>,
    pause: Pause,
}

impl State {
    /// One check: what the person does now, and the call it needs.
    async fn check(mut self, client: Option<Client>) -> State {
        let Some(client) = client.filter(|client| client.options().api_key.is_some()) else {
            self.heard = None;
            return self;
        };
        let now = Instant::now();
        if self.pause.holds(now) {
            return self;
        }
        let options = client.options();
        let who = (options.base_url.clone(), options.api_key.clone());
        let told = match &self.heard {
            Some((url, key, told)) if (url, key) == (&who.0, &who.1) => *told,
            _ => Told::Nothing,
        };
        let Some(active) = next(told, person_active(), now) else {
            self.heard = Some((who.0, who.1, told));
            return self;
        };
        if self.computer.is_none() {
            self.computer = computer_id();
        }
        let Some(computer_id) = self.computer.clone() else {
            return self;
        };
        let delivered = tell(&client, &self.pause, computer_id, active).await;
        self.heard = Some((who.0, who.1, after(told, active, delivered, now)));
        self
    }
}

/// This computer's id, as the Code store keeps it. None until its owner made one.
fn computer_id() -> Option<String> {
    let store = crate::local_store::open_in(&crate::paths::data_dir()?).ok()??;
    store.made_computer_id().ok()?
}

/// Tells Gateway whether the person is here. True when it took it.
async fn tell(client: &Client, pause: &Pause, computer_id: String, active: bool) -> bool {
    let Ok(body) = serde_json::to_value(Presence { computer_id, active }) else {
        return false;
    };
    let call = client.put(nexus_client::notifications::PHONE_PUSH_PRESENCE, body);
    match tokio::time::timeout(CALL_LIMIT, call).await {
        Ok(Ok(_)) => true,
        Ok(Err(error)) => {
            if pause.failed(&error, Instant::now()) {
                log::debug!("presence stops for an hour: Gateway answered {error}");
            } else {
                log::debug!("presence was not sent: {error}");
            }
            false
        }
        Err(_) => {
            log::debug!("presence was not sent: Gateway did not answer in time");
            false
        }
    }
}

#[cfg(test)]
#[path = "phone_presence_tests.rs"]
mod tests;
