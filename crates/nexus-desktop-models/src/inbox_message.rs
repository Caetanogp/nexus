//! Another session's message in this session's agent inbox, as the transcript shows it: who sent it, what it says and
//! how far it got. The app's `code/inbox_fold.rs` reads it from the `InboxSent`, `InboxEdited` and `InboxState`
//! events; `workspace/agent_messages.rs` draws it.

use nexus_workbench::event::{InboxRelation, InboxStatus, Sender, SessionAgent};

/// One inbox message, folded from its events.
#[derive(Debug, Clone, PartialEq)]
pub struct InboxMessage {
    /// The inbox's own id (`InboxSent::inbox_id`).
    pub inbox_id: i64,
    pub from: Sender,
    /// The agent its sender ran when it wrote. None when the message did not record it.
    pub agent: Option<SessionAgent>,
    pub relation: InboxRelation,
    /// The text as last written: an edit replaces it.
    pub text: String,
    /// When the inbox took it (ms since 1970).
    pub at: i64,
    pub state: InboxStatus,
    /// Why it was cancelled or expired: `sender`, `refused`, `target_archived` or `ttl`.
    pub reason: Option<String>,
    /// Its sender rewrote it while it waited.
    pub edited: bool,
    /// When its state last changed (ms since 1970): a read's time, and when a state swap may still move.
    pub state_at: i64,
    /// The event it sits at: the `User` row that carried it once delivered, or its `InboxState` once cancelled or
    /// expired. None while it waits: it is pinned after every other block.
    pub anchor: Option<i64>,
    /// It reached the agent while a turn ran (a steer, or the agent read its inbox), not as a turn of its own.
    pub during_turn: bool,
}

impl InboxMessage {
    /// It waits, pinned at the transcript's end.
    pub fn pinned(&self) -> bool {
        self.anchor.is_none()
    }
}
