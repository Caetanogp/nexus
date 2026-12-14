//! "Run in a subsession" on the person's own message: a proposal that revisits design decision D4 (only agents start
//! subsessions; `nexus_workbench::linked::SPAWNED_BY_PERSON` says what changed). The message's text starts a
//! subsession of the open session (`wb_subsession_start`) on the session's agent, model, effort and mode, in a
//! worktree of its own. It nests under the session in the sidebar, meets the same limits as an agent's start, asks no
//! consent (the person asked), and its result comes back to the session like any subsession's. It is one more icon in
//! the message's hover row, beside Rewind, Edit and Copy, and it says how it went in the window's notice, as Fork does
//! (the window's side is `Workspace::run_in_subsession`, beside Fork's in `fork_points.rs`).

use std::time::Duration;

use nexus_workbench::event::{PermissionMode, ThreadSummary};

use crate::code::CodeSession;

/// The hover action's tooltip.
pub(super) const RUN_IN_SUBSESSION: &str = "Run in a subsession";
/// What the notice says while the subsession is saved: its worktree is made after, beside the parent.
pub(super) const STARTING: &str = "Starting a subsession…";
/// The "Starting…" notice stays until the start answers, up to this.
pub(super) const STARTING_STAY: Duration = Duration::from_secs(120);

/// The start under way: its notice. One at a time, so a second click makes no second subsession.
pub(super) struct Starting {
    pub(super) notice: u64,
}

/// Whether the person's message offers "Run in a subsession": a message of theirs that takes Rewind and Edit
/// (`actionable`, `code_view::can_act_on`) and has words, in a session that may start subsessions. That is one whose
/// subsessions are on, not in Plan only, above the depth limit, and not a side chat, an archived session or a saved
/// provider's. The core checks the rest (limits, halts, the tree's pause) and says why it refused.
pub(super) fn offered(session: &CodeSession, actionable: bool, text: &str) -> bool {
    actionable
        && !text.trim().is_empty()
        && session.orchestration
        && session.mode != PermissionMode::Plan
        && !session.at_depth_limit
        && !session.side_chat
        && !session.archived
        && !session.saved_provider
}

/// What the notice says once the start answered.
pub(super) fn outcome(answer: &Result<serde_json::Value, String>) -> String {
    match answer {
        Ok(value) => match serde_json::from_value::<ThreadSummary>(value.clone()) {
            Ok(child) => format!("Started “{}” as a subsession.", child.title),
            Err(_) => "Started a subsession.".into(),
        },
        Err(error) => format!("Couldn't start the subsession: {error}"),
    }
}

/// The call that starts it: `wb_subsession_start` on the parent `parent`, with the message's `text`.
pub(super) fn start_call(parent: &str, text: &str) -> (&'static str, serde_json::Value) {
    (
        "wb_subsession_start",
        serde_json::json!({ "threadId": parent, "text": text }),
    )
}

#[cfg(test)]
#[path = "person_subsession_tests.rs"]
mod tests;
