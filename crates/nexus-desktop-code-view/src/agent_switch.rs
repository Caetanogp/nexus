//! An in-place Claude Code/Codex handoff on the session's original runner, waiting on the person's confirmation. The
//! app's `agent_switch.rs` asks for it, draws it and sends it.

use nexus_desktop_sessions::runs::{Runs, Source};
use nexus_workbench::agent_switch::AgentSwitch;

/// A switch of the open session's agent, until it is confirmed or dropped.
pub struct PendingSwitch {
    pub target: AgentSwitch,
    /// Where the session's commands went when the switch was asked: a different place drops it.
    pub source: Source,
    pub runs: Runs,
    pub busy: bool,
    pub skip_notice: bool,
    pub error: Option<String>,
    /// The session's context when the switch was asked, for the notice's size line.
    pub context_tokens: Option<u64>,
}
