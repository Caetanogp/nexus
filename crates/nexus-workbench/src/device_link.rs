//! The computer's side of the device link (`session_sync/LINK.md`): the phone controls this computer over one end-to-end
//! encrypted link, and Gateway keeps sign-in, trust, pairing and the encrypted history.
//!
//! - [`Api::run_device_link_until_shutdown`]: the link host of a computer that answers requests (the desktop app, its
//!   service, `nexus-host`, `nexus devices serve`). One per computer on the machine, by a lock in the store's `link/`
//!   folder.
//! - [`Workbench::run_thread_link`]: one `nexus claude` or `nexus codex` run. It attaches to its computer's link host
//!   and answers its own thread's commands and watches, or hosts the link itself when no host runs.
//! - [`legacy_mailbox`]: whether the mailbox loops run beside the link.
//!
//! A `request` runs through the mailbox's request code (`computer/link_request.rs`), a `command` through the control
//! loop's checks (`Workbench::control_direct`), a `watch` reads the local store. Nothing per message reaches Gateway.
//!
//! Nothing the computer sends on a link is dropped (LINK.md, section 5): every send waits for room in the link's
//! bounded outbox, and a watch that has to end says so with an `error` that names its thread.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use nexus_link::message::Message;
use tokio::sync::mpsc;

use crate::Workbench;

pub mod consent;
pub mod consent_answer;
mod host;
mod machine;
mod peer;
mod run;
pub(crate) mod serve;
mod state;
mod watch;

pub use state::{LinkState, read as read_state, reason_text as link_reason_text};
#[cfg(all(test, unix))]
mod routing_tests;

/// How long one message may wait for room on a phone's link before the link counts as stuck. Longer than a dropped
/// session is kept (`nexus_link::session::KEEP`): a send to a session waiting for its phone to resume waits for it.
const SEND_WAIT: Duration = Duration::from_secs(180);

/// A queue that hands messages to `send` one at a time, in order, each after the last one went out: for the
/// `command.state`s a synchronous callback reports, which must never be dropped.
fn in_order<F, Fut>(send: F) -> mpsc::UnboundedSender<Message>
where
    F: Fn(Message) -> Fut + Send + 'static,
    Fut: Future<Output = bool> + Send + 'static,
{
    let (queue, mut queued) = mpsc::unbounded_channel::<Message>();
    tokio::spawn(async move {
        while let Some(message) = queued.recv().await {
            if !send(message).await {
                break;
            }
        }
    });
    queue
}

/// The folder beside a store that holds its link host's lock and socket.
pub const LINK_DIR: &str = "link";
/// The direct listener's port, in `link_settings`.
const PORT_KEY: &str = "direct_port";
/// The person's same-network switch, in `link_settings`: `on`, or anything else for off.
const DIRECT_KEY: &str = "direct";

/// The mailbox switch (`NEXUS_LEGACY_MAILBOX`): off unless it says `1`, `true`, `yes` or `on`. With it off, the
/// device link carries requests and commands, and one drain takes the commands queued for a sleeping computer.
pub fn legacy_mailbox(env: &dyn Fn(&str) -> Option<String>) -> bool {
    env("NEXUS_LEGACY_MAILBOX")
        .is_some_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

/// The same-network switch kept in `store` ([`Workbench::same_network`]): off unless it was turned on.
pub fn same_network_in(store: &crate::store::Store) -> bool {
    store.link_setting(DIRECT_KEY).ok().flatten().as_deref() == Some("on")
}

/// Keeps the same-network switch in `store`: for the CLI, which keeps its switches in its own stores.
pub fn set_same_network_in(store: &crate::store::Store, on: bool) -> crate::Result<()> {
    store.set_link_setting(DIRECT_KEY, if on { "on" } else { "off" })
}

/// Whether a link host runs for the store at `store`: another process holds the lock in its `link/` folder.
pub fn host_running(store: &std::path::Path) -> bool {
    store
        .parent()
        .is_some_and(|dir| nexus_link::local::held(&dir.join(LINK_DIR)))
}

/// Tells the link host of the store in `data` (its `link/` folder) that the OS is about to sleep: it says
/// `bye{computer_sleeping}` to its linked phones (LINK.md, Reliability). False when no host serves there.
pub async fn will_sleep(data: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        nexus_link::local::will_sleep(&data.join(LINK_DIR)).await.is_ok()
    }
    #[cfg(not(unix))]
    {
        let _ = data;
        false
    }
}

impl Workbench {
    /// Whether the mailbox loops run beside the link ([`crate::Config::legacy_mailbox`]).
    pub fn legacy_mailbox(&self) -> bool {
        self.inner
            .config
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .legacy_mailbox
    }

    /// Whether phones on this network may reach this computer straight: the direct listener runs only while this and
    /// Remote control are on. Off until the person turns it on; phones reach the computer through the relay anyway.
    pub fn same_network(&self) -> bool {
        same_network_in(&self.store())
    }

    /// Turns the same-network path on or off for this computer, for every account on it. The link host opens or
    /// closes its port at its next refresh.
    pub fn set_same_network(&self, on: bool) -> crate::Result<crate::session_sync::control::Settings> {
        set_same_network_in(&self.store(), on)?;
        self.code_control()
    }

    /// The link folder of this store: `link/` beside its file. None for a store in memory.
    pub fn link_dir(&self) -> Option<PathBuf> {
        let file = self.store().file()?;
        Some(file.parent()?.join(LINK_DIR))
    }

    /// When each phone was last linked here, for the account signed in now: the Devices page's "last seen".
    pub fn linked_phones(&self) -> HashMap<String, i64> {
        let Some(backend) = self.inner.host.session_sync() else {
            return HashMap::new();
        };
        self.store().link_phones(backend.identity()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mailbox_stays_off_unless_switched_on() {
        let with = |value: Option<&str>| legacy_mailbox(&|_| value.map(String::from));
        for off in [None, Some(""), Some("0"), Some("false"), Some("off"), Some("maybe")] {
            assert!(!with(off), "{off:?}");
        }
        for on in ["1", "true", " On ", "yes"] {
            assert!(with(Some(on)), "{on}");
        }
    }
}
