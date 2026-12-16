//! A queued message being rewritten in the composer. The app starts, saves and ends the edit
//! (`workspace/queued_edit.rs`); its rules are `nexus_desktop_models::queued_edit`.

use nexus_desktop_composer::parked_draft::ParkedDraft;
use nexus_desktop_models::queued_edit::Before;
use nexus_desktop_sessions::queue_hold::QueueHold;

/// A queued message being rewritten in the composer. While it lives, the queue holds.
pub struct QueuedEdit {
    pub hold: QueueHold,
    /// The message as the edit found it, to tell an unchanged Save.
    pub before: Before,
    /// The person's draft, kept here when the place has no drafts store to park it in.
    pub stashed: Option<ParkedDraft>,
    /// A Save with files or images is on its way.
    pub saving: bool,
}

impl QueuedEdit {
    /// The queued message's place in the queue.
    pub fn seq(&self) -> i64 {
        self.hold.seq()
    }
}
