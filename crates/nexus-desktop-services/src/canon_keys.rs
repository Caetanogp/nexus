//! Default-off switch for the canon's new keys: Ask about Nexus (Cmd+Shift+/), and Ctrl+Cmd+N for a new window on a Mac.
//! With it off, the app binds and lists the keys it had.

use std::sync::OnceLock;

/// Whether the canon's new keys are on in this process: the switch says `on`. Unset or anything else: off.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::config::canon_keys_is_on())
}
