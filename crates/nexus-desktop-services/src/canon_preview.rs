//! Default-off switches for canon UI capabilities still gated for production cutover.

use std::sync::OnceLock;

/// Whether canon plan answers that set permission modes, "Ask the agent to fix it" on failed steps, and the sub-agent
/// group card are on in this process.
pub fn transcript_actions() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::config::canon_transcript_actions_is_on())
}

/// Whether ⇧Tab at the start of a Code prompt cycles permission modes (and the mode chip tooltip names it) in this
/// process.
pub fn shift_tab_modes() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::config::shift_tab_modes_is_on())
}
