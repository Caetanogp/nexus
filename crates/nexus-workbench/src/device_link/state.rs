//! The link host's state (LINK.md, Reliability), for the person: the desktop's Remote control panel,
//! `nexus devices serve` and the `nexus claude` / `nexus codex` footer. The host writes it to `host.state` in its link
//! folder when it changes; readers in other processes read it there, and read `off` while no host holds the folder's
//! lock.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The file in the link folder that holds the host's state.
pub const STATE_FILE: &str = "host.state";

/// Where the link host stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum LinkState {
    /// No link host runs.
    Off,
    /// The host runs and is reaching Gateway; nothing listens yet.
    Connecting,
    /// Phones can link: the relay is up, or the direct listener listens, or both.
    Ready { phones: usize, relay: bool, direct: bool },
    /// Phones cannot link, and why: `signed_out`, `revoked`, `replaced`, `network`, `proxy`, `gateway_restart`,
    /// `remote_control_off` or `policy`.
    Error { reason: String },
}

impl LinkState {
    pub fn ready(phones: usize, relay: bool, direct: bool) -> Self {
        LinkState::Ready { phones, relay, direct }
    }

    pub fn error(reason: &str) -> Self {
        LinkState::Error {
            reason: reason.to_string(),
        }
    }

    /// One line for the person.
    pub fn describe(&self) -> String {
        match self {
            LinkState::Off => "off".into(),
            LinkState::Connecting => "connecting".into(),
            LinkState::Ready { phones, relay, direct } => {
                let paths = match (relay, direct) {
                    (true, true) => "relay and direct",
                    (true, false) => "relay",
                    _ => "direct",
                };
                let phones = match phones {
                    0 => "no phone linked".to_string(),
                    1 => "1 phone linked".to_string(),
                    n => format!("{n} phones linked"),
                };
                format!("ready ({paths}, {phones})")
            }
            LinkState::Error { reason } => format!("error: {}", reason_text(reason)),
        }
    }
}

/// An error reason in the person's words.
pub fn reason_text(reason: &str) -> &'static str {
    match reason {
        "signed_out" => "signed out of Nexus",
        "revoked" => "this computer is not a trusted device",
        "replaced" => "another link host took over this computer",
        "proxy" => "the proxy refused the connection",
        "gateway_restart" => "Nexus Gateway is restarting",
        "remote_control_off" => "Remote control is off",
        "policy" => "your organization keeps session content on this computer",
        "device_approval_required" => "approve this device from one of your trusted devices",
        _ => "Nexus Gateway can't be reached",
    }
}

/// Writes `state` for the readers; a write that fails only leaves the last one.
pub(crate) fn write(dir: &Path, state: &LinkState) {
    let Ok(json) = serde_json::to_vec(state) else { return };
    let temporary = dir.join(format!("{STATE_FILE}.{}", std::process::id()));
    if std::fs::write(&temporary, json).is_ok() && std::fs::rename(&temporary, dir.join(STATE_FILE)).is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
}

/// The state of the link host for the link folder `dir`: `off` while no host holds its lock.
pub fn read(dir: &Path) -> LinkState {
    if !nexus_link::local::held(dir) {
        return LinkState::Off;
    }
    std::fs::read(dir.join(STATE_FILE))
        .ok()
        .and_then(|json| serde_json::from_slice(&json).ok())
        .unwrap_or(LinkState::Connecting)
}

impl crate::Workbench {
    /// The state of this store's link host, in this process or another.
    pub fn link_state(&self) -> LinkState {
        match self.link_dir() {
            Some(dir) => read(&dir),
            None => LinkState::Off,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(std::path::PathBuf);

    impl Dir {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_state_reads_back_and_is_off_without_a_host() {
        let dir = std::env::temp_dir().join(format!("nexus-link-state-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let dir = Dir(dir);
        let ready = LinkState::ready(2, true, false);
        assert_eq!(
            serde_json::to_value(&ready).expect("json"),
            serde_json::json!({"state": "ready", "phones": 2, "relay": true, "direct": false})
        );
        assert_eq!(ready.describe(), "ready (relay, 2 phones linked)");
        write(dir.path(), &ready);
        assert_eq!(read(dir.path()), LinkState::Off, "no host holds the lock");
        let lock = nexus_link::local::try_lock(dir.path()).expect("lock").expect("free");
        assert_eq!(read(dir.path()), ready);
        write(dir.path(), &LinkState::error("proxy"));
        assert_eq!(read(dir.path()).describe(), "error: the proxy refused the connection");
        drop(lock);
    }
}
