//! The link host's `serve` socket to the session server (`nexus_link::serve`): Gateway holds this computer's remote
//! control sessions. It runs only while the person said yes to "Enable Remote control on this computer?" and Remote
//! control is on ([`crate::Workbench::serves_sessions`]): nothing uploads before a yes. One socket per computer, from
//! the link host that holds the computer's lock. The first time it has someone to dial as in a run, it records the yes
//! with Gateway again (`PUT /v1/computers/consent`, idempotent).
//!
//! Over the socket the computer uploads each session's list row and events, and runs the commands and requests
//! Gateway passes down through the link's own checks (`session.rs`). Where the socket stands goes to the store, for the
//! Remote control panel ([`server_state`]).

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use nexus_link::gateway::Target;
use nexus_link::serve::{Link, State};

use super::host::Host;
use crate::session_sync::Identity;

mod carry;
mod plan;
mod session;

pub(crate) use session::{account, carried};

/// Where the `serve` socket stands, in `link_settings`: `up`, `connecting`, `store_full`, `refused:<code>` or
/// `down:<reason>`, for the account it dialled as ([`tagged`]). Empty while the socket is not wanted.
pub(crate) const STATE_KEY: &str = "session_server";

/// `word` as kept for `identity`'s account. A value kept for another account, or before an account was kept with it,
/// reads as nothing ([`untagged`]): after a switch, the last account's answer never stands for the new one.
pub(crate) fn tagged(identity: &Identity, word: &str) -> String {
    format!("{}\n{}\n{word}", identity.scope, identity.user)
}

/// The word kept for `identity`'s account in `value`, if `value` is that account's.
pub(super) fn untagged<'a>(identity: &Identity, value: &'a str) -> Option<&'a str> {
    value
        .strip_prefix(identity.scope.as_str())?
        .strip_prefix('\n')?
        .strip_prefix(identity.user.as_str())?
        .strip_prefix('\n')
}

/// The panel's word for `state`.
pub(crate) fn server_state(state: &State) -> String {
    match state {
        State::Idle => String::new(),
        State::Connecting => "connecting".into(),
        State::Up => "up".into(),
        State::Refused(code) => format!("refused:{code}"),
        State::Down(reason) => format!("down:{reason}"),
    }
}

impl crate::Workbench {
    /// `key`'s word for `identity`'s account. None when it is another account's, or empty.
    fn account_setting(&self, key: &str, identity: &Identity) -> Option<String> {
        let value = self.store().link_setting(key).ok().flatten()?;
        untagged(identity, &value)
            .filter(|word| !word.is_empty())
            .map(String::from)
    }

    /// Where `identity`'s `serve` socket stands, as the link host last wrote it ([`STATE_KEY`]). None while it is not
    /// wanted, or when the link host last dialled as another account.
    pub(crate) fn session_server_state(&self, identity: &Identity) -> Option<String> {
        self.account_setting(STATE_KEY, identity)
    }

    /// The sync ids of the sessions the session server holds, which sealed sync leaves alone: no upload, key copy,
    /// backfill, key wave, archive or deletion check. A session counts once Gateway confirmed it holds it
    /// ([`crate::store::Kept::confirmed`]). While Gateway's store is full, only a session whose sealed copy is gone
    /// counts: the rest go on sealed sync, so none is left on neither. While this computer may not serve them (the
    /// person's answer or Remote control is off, or Gateway refused the socket, as for an end-to-end org), every one
    /// goes back to sealed sync first ([`crate::store::Store::release_served`]), and the set is empty. Until Gateway
    /// says every phone reads the session server ([`Self::viewers_ready`]), the set is empty too: sealed sync goes on
    /// beside the session server, and a session whose sealed copy went seals again, whole, under a new id.
    pub(crate) fn held_sessions(&self, backend: &dyn crate::session_sync::Backend) -> HashSet<String> {
        let identity = backend.identity();
        let state = self.session_server_state(identity);
        let refused = state.as_deref().is_some_and(|state| state.starts_with("refused:"));
        let full = state.as_deref() == Some("store_full");
        if !self.serves_sessions(backend) || refused {
            if let Ok(released) = self.store().release_served(identity)
                && released > 0
            {
                eprintln!("nexus-workbench: session server: {released} sessions go back to sealed sync");
            }
            return HashSet::new();
        }
        if !self.viewers_ready(identity) {
            if let Ok(resealed) = self.store().reseal_served(identity)
                && resealed > 0
            {
                eprintln!("nexus-workbench: session server: {resealed} sessions seal again");
            }
            return HashSet::new();
        }
        self.store()
            .kept(identity)
            .unwrap_or_default()
            .into_iter()
            .filter(|kept| kept.sealed_deleted || (kept.confirmed && !full))
            .map(|kept| kept.sync_id)
            .collect()
    }

    /// Whether sealed sync must leave `sync_id` alone now: the session server holds it and its sealed copy is gone.
    /// Read under the session's sync lock, after a pass chose it ([`Self::held_sessions`] runs before).
    pub(crate) fn sealed_copy_gone(&self, identity: &crate::session_sync::Identity, sync_id: &str) -> bool {
        self.store()
            .kept(identity)
            .unwrap_or_default()
            .iter()
            .any(|kept| kept.sync_id == sync_id && kept.sealed_deleted)
    }

    /// Deletes from the session server the old copies of sessions that went back to sealed sync under a new id
    /// ([`crate::store::Store::release_served`]). A copy that failed stays listed for the next pass. Returns how many
    /// are left.
    pub(crate) async fn delete_old_server_copies(
        &self,
        backend: &dyn crate::session_sync::Backend,
        computer_id: &str,
    ) -> usize {
        let identity = backend.identity();
        let old = self.store().old_server_copies(identity).unwrap_or_default();
        let mut left = 0;
        for server_id in old {
            match backend.delete_served_session(computer_id, &server_id).await {
                Ok(()) => {
                    let _ = self.store().forget_old_server_copy(identity, &server_id);
                }
                Err(error) => {
                    left += 1;
                    eprintln!("nexus-workbench: session server: an old session copy stays for now: {error}");
                }
            }
        }
        left
    }
}

/// Deletes the session server's old session copies once a minute while the host runs
/// ([`crate::Workbench::delete_old_server_copies`]).
pub(super) async fn delete_old_copies(host: Arc<Host>) {
    loop {
        if let Some(state) = host.state() {
            delete_old_copies_once(host.computer.as_ref(), &state).await;
        }
        tokio::time::sleep(ASK_AGAIN).await;
    }
}

/// One pass of [`delete_old_copies`]. Only a computer whose store keeps its own copies deletes them: a CLI run that
/// hosts the desktop app's computer does not, because its store lists the CLI computer's old copies, and a delete
/// under the desktop's id could take a copy the desktop app serves.
pub(super) async fn delete_old_copies_once(computer: &dyn super::host::Computer, state: &super::host::State) {
    if computer.keeps_old_copies() {
        computer
            .workbench()
            .delete_old_server_copies(state.backend.as_ref(), &state.info.computer_id)
            .await;
    }
}

/// Gateway's word on whether an account's organization keeps end-to-end encrypted sessions, in `link_settings`: `1` or
/// `0` from `GET /v1/computers/consent`, for the account Gateway answered ([`tagged`]). Absent until it answered.
pub(crate) const END_TO_END_KEY: &str = "session_server_end_to_end";
/// Gateway's last word on whether every phone on an account reads the session server (`viewersReady`), in
/// `link_settings`: `1` or `0` from the `serve` socket or `GET /v1/computers/consent`, for that account ([`tagged`]).
const VIEWERS_READY_KEY: &str = "session_server_viewers_ready";
/// How long after a failed read Gateway's record is read again.
const ASK_AGAIN: Duration = Duration::from_secs(60);
/// How often an end-to-end organization's record is read again: an admin can turn the setting off.
const END_TO_END_RECHECK: Duration = Duration::from_secs(10 * 60);
/// How often the link host looks for a new account to ask Gateway about.
const LOOK: Duration = Duration::from_secs(5);

impl crate::Workbench {
    /// Whether `identity`'s organization keeps end-to-end encrypted sessions, as Gateway last said. None until it
    /// answered for this account. Such an organization stays on sealed sync, and the question is not asked.
    pub(crate) fn end_to_end_org(&self, identity: &Identity) -> Option<bool> {
        let refused = self.session_server_state(identity).as_deref() == Some("refused:end_to_end_org");
        match self.account_setting(END_TO_END_KEY, identity).as_deref() {
            _ if refused => Some(true),
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        }
    }

    /// Keeps Gateway's word on whether `identity`'s organization keeps end-to-end encrypted sessions.
    pub(crate) fn set_end_to_end_org(&self, identity: &Identity, end_to_end: bool) {
        let word = if end_to_end { "1" } else { "0" };
        let _ = self.store().set_link_setting(END_TO_END_KEY, &tagged(identity, word));
    }

    /// Whether Gateway last said every phone on `identity`'s account reads the session server: only then may a served
    /// session's sealed copy go. False until Gateway says so; a lost socket keeps the last word.
    pub(crate) fn viewers_ready(&self, identity: &Identity) -> bool {
        self.account_setting(VIEWERS_READY_KEY, identity).as_deref() == Some("1")
    }

    /// Keeps Gateway's last word on `viewersReady` for `identity`'s account.
    pub(crate) fn set_viewers_ready(&self, identity: &Identity, ready: bool) {
        let value = tagged(identity, if ready { "1" } else { "0" });
        let store = self.store();
        if store.link_setting(VIEWERS_READY_KEY).ok().flatten() != Some(value.clone()) {
            let _ = store.set_link_setting(VIEWERS_READY_KEY, &value);
        }
    }
}

/// Whether the link host reads Gateway's record now. `said`: what Gateway last said for this account. `since`: how long
/// ago this run asked for this account, None when it has not. Each run asks once for each account it signs in as; a
/// failed read is tried again after a minute, and an end-to-end organization's every ten minutes.
fn asks_gateway(said: Option<bool>, since: Option<Duration>) -> bool {
    match (said, since) {
        (_, None) => true,
        (None, Some(since)) => since >= ASK_AGAIN,
        (Some(true), Some(since)) => since >= END_TO_END_RECHECK,
        (Some(false), Some(_)) => false,
    }
}

/// Reads Gateway's record of this device's answer for each account the host signs in as ([`asks_gateway`]): whether
/// the organization keeps end-to-end encrypted sessions decides whether the question is asked at all. Gateway's
/// `acceptedAt` never stands for an answer here.
pub(super) async fn ask_gateway(host: Arc<Host>) {
    let mut asked: Option<(Identity, Instant)> = None;
    loop {
        if let Some(state) = host.state() {
            let wb = host.computer.workbench();
            let identity = state.backend.identity();
            let said = wb.account_setting(END_TO_END_KEY, identity).map(|word| word == "1");
            let since = asked
                .as_ref()
                .filter(|(who, _)| who == identity)
                .map(|(_, at)| at.elapsed());
            if asks_gateway(said, since) {
                asked = Some((identity.clone(), Instant::now()));
                if let Ok(record) = state.backend.remote_control_record().await {
                    wb.set_end_to_end_org(identity, record.end_to_end);
                    wb.set_viewers_ready(identity, record.viewers_ready);
                }
            }
        }
        tokio::time::sleep(LOOK).await;
    }
}

/// The `serve` socket's view of the link host, and whether this run recorded the person's yes with Gateway yet.
pub(super) struct ServeLeg(pub Arc<Host>, pub AtomicBool);

impl ServeLeg {
    pub(super) fn new(host: Arc<Host>) -> ServeLeg {
        ServeLeg(host, AtomicBool::new(false))
    }

    /// Keeps where the socket stands, for the account the host is signed in as.
    fn show(&self, word: &str) {
        let value = match self.0.state() {
            Some(state) if !word.is_empty() => tagged(state.backend.identity(), word),
            _ => String::new(),
        };
        let store = self.0.computer.workbench().store();
        if store.link_setting(STATE_KEY).ok().flatten() != Some(value.clone()) {
            let _ = store.set_link_setting(STATE_KEY, &value);
        }
    }
}

impl nexus_link::serve::Computer for ServeLeg {
    fn target(&self) -> Option<Target> {
        let state = self.0.state().filter(|state| state.enabled && !state.untrusted)?;
        if !self.0.computer.workbench().serves_sessions(state.backend.as_ref()) {
            return None;
        }
        if !self.1.swap(true, Ordering::SeqCst) {
            let backend = state.backend.clone();
            nexus_task::spawn(async move {
                if let Err(error) = backend.remote_control_consent(true).await {
                    eprintln!("nexus-workbench: Gateway did not record the Remote control answer: {error}");
                }
            });
        }
        Some(Target {
            gateway: state.access.gateway,
            computer_id: state.info.computer_id,
            device_id: state.device,
            token: state.access.token,
            client: state.access.client,
        })
    }

    fn now_ms(&self) -> i64 {
        self.0
            .state()
            .map(|state| state.backend.control_now())
            .unwrap_or_else(crate::now_ms)
    }

    fn sign(&self, message: &str) -> [u8; 64] {
        self.0
            .state()
            .and_then(|state| state.backend.link_sign(message.as_bytes()))
            .unwrap_or([0; 64])
    }

    fn state(&self, state: State) {
        if state == State::Refused(nexus_link::serve::END_TO_END_ORG.into())
            && let Some(host) = self.0.state()
        {
            // Kept until Gateway's record says otherwise (`ask_gateway`): the question is not asked meanwhile.
            self.0
                .computer
                .workbench()
                .set_end_to_end_org(host.backend.identity(), true);
        }
        self.show(&server_state(&state));
    }

    fn consent(&self) -> BoxFuture<'static, bool> {
        let Some(state) = self.0.state() else {
            return Box::pin(async { false });
        };
        // Only a yes kept here is ever sent: Gateway's 403 never makes one.
        if !self.0.computer.workbench().serves_sessions(state.backend.as_ref()) {
            return Box::pin(async { false });
        }
        Box::pin(async move { state.backend.remote_control_consent(true).await.is_ok() })
    }

    fn serve(&self, link: Link) -> BoxFuture<'static, ()> {
        let host = self.0.clone();
        let Some(state) = host.state().filter(|state| state.enabled) else {
            return Box::pin(async {});
        };
        let full = {
            let leg = ServeLeg::new(host.clone());
            Arc::new(move || leg.show("store_full"))
        };
        Box::pin(session::run(host.computer.clone(), state, link, full, host.hub.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_is_asked_for_each_account_and_again_while_its_organization_is_end_to_end() {
        let minute = Duration::from_secs(60);
        assert!(
            asks_gateway(Some(false), None),
            "an account this run has not asked about"
        );
        assert!(asks_gateway(Some(true), None), "an answer kept from an earlier run");
        assert!(!asks_gateway(Some(false), Some(minute * 60)), "asked once a run");
        assert!(!asks_gateway(Some(true), Some(minute)));
        assert!(
            asks_gateway(Some(true), Some(minute * 10)),
            "an admin may have turned it off"
        );
        assert!(!asks_gateway(None, Some(minute / 2)), "a failed read waits");
        assert!(asks_gateway(None, Some(minute)));
    }
}
