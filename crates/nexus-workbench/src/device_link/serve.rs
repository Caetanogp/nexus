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

use futures::future::BoxFuture;
use nexus_link::gateway::Target;
use nexus_link::serve::{Link, State};

use super::host::Host;

mod plan;
mod session;

/// Where the `serve` socket stands, in `link_settings`: `up`, `connecting`, `store_full`, `refused:<code>` or
/// `down:<reason>`. Empty while the socket is not wanted.
pub(crate) const STATE_KEY: &str = "session_server";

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
    /// Where the `serve` socket stands, as the link host last wrote it ([`STATE_KEY`]). None while it is not wanted.
    pub(crate) fn session_server_state(&self) -> Option<String> {
        self.store()
            .link_setting(STATE_KEY)
            .ok()
            .flatten()
            .filter(|word| !word.is_empty())
    }

    /// The sync ids of the sessions the session server holds, which sealed sync leaves alone: no upload, key copy,
    /// backfill, key wave, archive or deletion check. While this computer may not serve them (the person's
    /// answer or Remote control is off, or Gateway refused the socket, as for an end-to-end org), every one
    /// goes back to sealed sync first ([`crate::store::Store::release_served`]), and the set is empty.
    pub(crate) fn held_sessions(&self, backend: &dyn crate::session_sync::Backend) -> HashSet<String> {
        let identity = backend.identity();
        let refused = self
            .session_server_state()
            .is_some_and(|state| state.starts_with("refused:"));
        if !self.serves_sessions(backend) || refused {
            if let Ok(released) = self.store().release_served(identity)
                && released > 0
            {
                eprintln!("nexus-workbench: session server: {released} sessions go back to sealed sync");
            }
            return HashSet::new();
        }
        self.store()
            .kept(identity)
            .unwrap_or_default()
            .into_iter()
            .map(|kept| kept.sync_id)
            .collect()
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
            host.computer
                .workbench()
                .delete_old_server_copies(state.backend.as_ref(), &state.info.computer_id)
                .await;
        }
        tokio::time::sleep(ASK_AGAIN).await;
    }
}

/// Gateway's word on whether this account's organization keeps end-to-end encrypted sessions, in `link_settings`:
/// `1` or `0`, from `GET /v1/computers/consent`. Absent until Gateway answered.
pub(crate) const END_TO_END_KEY: &str = "session_server_end_to_end";
/// How long after a failed read Gateway's record is read again.
const ASK_AGAIN: std::time::Duration = std::time::Duration::from_secs(60);

impl crate::Workbench {
    /// Whether this account's organization keeps end-to-end encrypted sessions, as Gateway last said. None until it
    /// answered. Such an organization stays on sealed sync, and the question is not asked.
    pub(crate) fn end_to_end_org(&self) -> Option<bool> {
        let refused = self.session_server_state().as_deref() == Some("refused:end_to_end_org");
        let said = self.store().link_setting(END_TO_END_KEY).ok().flatten();
        match said.as_deref() {
            _ if refused => Some(true),
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        }
    }
}

/// Reads Gateway's record of this device's answer once a run, as soon as the host is signed in: whether the
/// organization keeps end-to-end encrypted sessions decides whether the question is asked at all. Gateway's
/// `acceptedAt` never stands for an answer here.
pub(super) async fn ask_gateway(host: Arc<Host>) {
    loop {
        if let Some(state) = host.state()
            && let Ok(record) = state.backend.remote_control_record().await
        {
            let word = if record.end_to_end { "1" } else { "0" };
            let _ = host.computer.workbench().store().set_link_setting(END_TO_END_KEY, word);
            return;
        }
        tokio::time::sleep(ASK_AGAIN).await;
    }
}

/// The `serve` socket's view of the link host, and whether this run recorded the person's yes with Gateway yet.
pub(super) struct ServeLeg(pub Arc<Host>, pub AtomicBool);

impl ServeLeg {
    pub(super) fn new(host: Arc<Host>) -> ServeLeg {
        ServeLeg(host, AtomicBool::new(false))
    }

    fn show(&self, word: &str) {
        let store = self.0.computer.workbench().store();
        if store.link_setting(STATE_KEY).ok().flatten().as_deref() != Some(word) {
            let _ = store.set_link_setting(STATE_KEY, word);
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
            tokio::spawn(async move {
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
        if state == State::Refused(nexus_link::serve::END_TO_END_ORG.into()) {
            // Kept until Gateway's record says otherwise (`ask_gateway`): the question is not asked meanwhile.
            let _ = self
                .0
                .computer
                .workbench()
                .store()
                .set_link_setting(END_TO_END_KEY, "1");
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
        Box::pin(session::run(host.computer.clone(), state, link, full))
    }
}
