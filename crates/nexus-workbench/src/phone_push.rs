//! Pushes to the person's phones for the sessions Gateway does not hold. When this computer serves its sessions to
//! Gateway ([`Workbench::serves_sessions`]), Gateway sees each moment and pushes with its content itself. Otherwise
//! (an organization that keeps end-to-end encrypted sessions, or no yes to Remote control here) only this computer
//! sees the moment, so it asks Gateway for a push that names the moment and nothing of its content
//! (`POST /v1/notifications/phone-push/send`). Gateway sends each moment once, by computer, session, kind and `seq`.
//!
//! The moments are the ones the desktop notifies: an approval or a question ("needs you") and a finished turn. A
//! session counts when the person's phones can see it: synced for the account signed in now, Remote control on here,
//! and the organization lets session content leave this computer.
//!
//! No push goes while the person is at this computer ([`crate::Host::person_active`]); Gateway checks that too, from
//! the presence each computer reports (`PUT /v1/notifications/phone-push/presence`, [`Presence`]). A failure is
//! logged and never shown. A 404 or 503 (an older Gateway, or no push service there) stops the calls for an hour
//! ([`Pause`]).

use nexus_task::SpawnBoxed;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::Workbench;
use crate::event::{StoredEvent, TurnStatus, WbEvent};
use crate::session_sync::ContentPolicy;

/// How long a 404 or 503 stops the calls.
pub const PAUSE: Duration = Duration::from_secs(60 * 60);
/// How long a call may take.
const CALL_LIMIT: Duration = Duration::from_secs(20);

/// The moment a push names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An approval or a question waits for the person.
    NeedsYou,
    /// A turn finished.
    Finished,
}

/// The moment `event` is, when it is worth a push.
pub fn kind_of(event: &WbEvent) -> Option<Kind> {
    match event {
        WbEvent::Approval { .. } => Some(Kind::NeedsYou),
        WbEvent::TurnEnd {
            status: TurnStatus::Completed,
            ..
        } => Some(Kind::Finished),
        _ => None,
    }
}

/// What decides whether this computer asks for a push.
#[derive(Debug, Clone, Copy, Default)]
pub struct Gate {
    /// This computer serves its sessions to Gateway, which then pushes itself.
    pub serves_sessions: bool,
    /// Remote control is on here.
    pub control_on: bool,
    /// The session is synced for the account signed in now, and its content may leave this computer.
    pub phone_sees: bool,
    /// Whether the person is at this computer. None: not known here.
    pub person_active: Option<bool>,
    /// A 404 or 503 stopped the calls ([`Pause`]).
    pub paused: bool,
}

/// The push `event` asks for, at `gate`. None for a moment Gateway pushes itself, a session no phone sees, a person who
/// is at this computer, or while the calls are paused.
pub fn decide(event: &WbEvent, gate: &Gate) -> Option<Kind> {
    let kind = kind_of(event)?;
    let ours = !gate.serves_sessions && gate.control_on && gate.phone_sees;
    (ours && gate.person_active != Some(true) && !gate.paused).then_some(kind)
}

/// The body of `POST /v1/notifications/phone-push/send`. No title and no text: Gateway learns only which moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Push {
    pub kind: Kind,
    pub computer_id: String,
    /// The session as the phone knows it: its synced id.
    pub session_id: String,
    /// The moment's event number as the phone counts it: from 0.
    pub seq: i64,
}

/// The body of `PUT /v1/notifications/phone-push/presence`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Presence {
    pub computer_id: String,
    pub active: bool,
}

/// Whether `error` stops the calls for [`PAUSE`]: Gateway has no such route (404), or no push service (503).
pub fn pauses(error: &nexus_client::Error) -> bool {
    matches!(error, nexus_client::Error::Core(core) if matches!(core.status, 404 | 503))
}

/// When the calls may start again after a 404 or 503.
#[derive(Debug, Default)]
pub struct Pause(Mutex<Option<Instant>>);

impl Pause {
    /// Whether the calls stay stopped at `now`.
    pub fn holds(&self, now: Instant) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some_and(|until| now < until)
    }

    /// Notes a failed call at `now`. True when it stops the calls ([`pauses`]).
    pub fn failed(&self, error: &nexus_client::Error, now: Instant) -> bool {
        if !pauses(error) {
            return false;
        }
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(now + PAUSE);
        true
    }
}

/// The calls of this process. One Gateway answers them all.
static SENDS: Pause = Pause(Mutex::new(None));

impl Workbench {
    /// After `stored` is kept and shown: asks Gateway for a push when it is a moment only this computer sees.
    pub(crate) fn phone_push(&self, stored: &StoredEvent) {
        if kind_of(&stored.event).is_none() {
            return;
        }
        let Some((gate, push)) = self.phone_push_gate(stored) else {
            return;
        };
        let Some(kind) = decide(&stored.event, &gate) else {
            return;
        };
        let Some(client) = self.inner.host.phone_push_gateway() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let body = Push { kind, ..push };
        runtime.spawn_boxed(async move {
            let Ok(body) = serde_json::to_value(&body) else {
                return;
            };
            let call = client.post(nexus_client::notifications::PHONE_PUSH_SEND, body);
            match tokio::time::timeout(CALL_LIMIT, call).await {
                Ok(Ok(_)) => {}
                Ok(Err(error)) if SENDS.failed(&error, Instant::now()) => {
                    eprintln!("nexus-workbench: phone pushes stop for an hour: Gateway answered {error}");
                }
                Ok(Err(error)) => eprintln!("nexus-workbench: a phone push was not sent: {error}"),
                Err(_) => eprintln!("nexus-workbench: a phone push was not sent: Gateway did not answer in time"),
            }
        });
    }

    /// What decides a push of `stored`, and the push without its kind. None when this computer has no synced account
    /// now, or no id.
    fn phone_push_gate(&self, stored: &StoredEvent) -> Option<(Gate, Push)> {
        let backend = self.inner.host.session_sync()?;
        if !self.persistent() || !backend.supports_control() || !self.sync_current(backend.as_ref()) {
            return None;
        }
        let (control_on, target, computer_id) = {
            let store = self.store();
            let control_on = store
                .control_enabled_in(backend.identity(), backend.device_trust())
                .unwrap_or(false);
            let target = store.sync_target(&stored.thread_id).ok().flatten();
            (control_on, target, store.computer_id().ok()?)
        };
        let target = target.filter(|target| !target.deleted && target.identity == *backend.identity());
        let content_leaves = self.read_policy(backend.as_ref()) != Some(ContentPolicy::NeverLeaves);
        let gate = Gate {
            serves_sessions: self.serves_sessions(backend.as_ref()),
            control_on,
            phone_sees: target.is_some() && content_leaves,
            person_active: self.inner.host.person_active(),
            paused: SENDS.holds(Instant::now()),
        };
        let push = Push {
            kind: Kind::Finished,
            computer_id,
            session_id: target.map(|target| target.sync_id).unwrap_or_default(),
            // The phone counts from 0 (`device_link/watch.rs`).
            seq: (stored.seq - 1).max(0),
        };
        Some((gate, push))
    }
}

#[cfg(test)]
#[path = "phone_push_tests.rs"]
mod tests;
