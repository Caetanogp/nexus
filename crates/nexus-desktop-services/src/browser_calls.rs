//! The agent's browser calls, between the app's socket and the windows' Browser.
//!
//! The socket and the Code session code post a [`Call`] here. The windows take the calls with [`open`] and answer
//! them (`side/browser/agent.rs` in the app). Permission requests are pruned through a hook the app sets at start.

use std::sync::{Arc, OnceLock};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde_json::Value;

/// Whether a run's credential still holds (the run goes on, the same person, the same organization).
pub type Guard = Arc<dyn Fn() -> bool + Send + Sync>;

/// The authenticated source of a browser call: this build's store and its organization, and the server whose
/// session made it, if any (`machines/server_tools.rs`). This is internal provenance, never request JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalOrigin {
    pub data: std::path::PathBuf,
    pub scope: String,
    /// The SSH server whose session made the call; `None` for a session on this computer.
    pub machine: Option<String>,
}

/// One call of the agent's browser server, from the app's socket.
pub struct Call {
    pub origin: LocalOrigin,
    /// The session whose run made it, and the run.
    pub thread: String,
    pub run: String,
    pub message: Value,
    /// Whether the run's credential still holds.
    pub valid: Guard,
    pub reply: std::sync::mpsc::Sender<Value>,
}

static CALLS: OnceLock<UnboundedSender<Call>> = OnceLock::new();
static PRUNE: OnceLock<fn()> = OnceLock::new();

/// The calls, for the one place that answers them. `None` when that place already took them.
pub fn open() -> Option<UnboundedReceiver<Call>> {
    let (send, calls) = unbounded::<Call>();
    CALLS.set(send).ok().map(|()| calls)
}

/// Hand a call to the windows. False before they answer calls ([`open`]).
pub fn post(call: Call) -> bool {
    CALLS.get().is_some_and(|calls| calls.unbounded_send(call).is_ok())
}

/// Set how [`prune_invalid`] drops the permission requests of runs that ended. The app sets it at start, and tests
/// that end runs set it too. The first one set stays.
pub fn set_prune(prune: fn()) {
    let _ = PRUNE.set(prune);
}

/// Drop the permission requests whose run ended. Nothing happens before the app sets the hook.
pub fn prune_invalid() {
    if let Some(prune) = PRUNE.get() {
        prune();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call() -> Call {
        let (reply, _) = std::sync::mpsc::channel();
        Call {
            origin: LocalOrigin {
                data: "data".into(),
                scope: "org".into(),
                machine: None,
            },
            thread: "t-1".into(),
            run: "r-1".into(),
            message: Value::Null,
            valid: Arc::new(|| true),
            reply,
        }
    }

    #[test]
    fn calls_reach_the_one_place_that_opened_them() {
        assert!(!post(call()), "nobody answers before open");
        let mut calls = open().expect("first open takes the calls");
        assert!(open().is_none(), "a second open gets nothing");
        assert!(post(call()));
        let got = calls.try_recv().expect("a call waits");
        assert_eq!(got.thread, "t-1");
        prune_invalid();
    }
}
