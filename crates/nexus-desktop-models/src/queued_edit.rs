//! Rewriting a queued message in the composer: its rules. The edit itself (the hold, the draft it parks, Save and
//! Cancel) is the app's `workspace/queued_edit.rs`; its drawing is `nexus_desktop_ui::queued_edit`.

/// The composer's note when the message left the queue while it was being rewritten.
pub const LEFT_QUEUE: &str = "That message already left the queue. Your edit is still here as a new message.";

/// A queued message's words and the names of its files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Before {
    pub text: String,
    pub files: Vec<String>,
}

/// The edit's own draft key: apart from the session's, and kept in memory only (`draft-`, `drafts/model.rs`).
pub fn edit_key(thread: &str, seq: i64) -> String {
    format!("draft-queued-edit:{thread}:{seq}")
}

/// The edit's draft key for a message still on this computer (`waiting` id `id`): apart from the machine-queued ones'.
pub fn waiting_edit_key(thread: &str, id: u64) -> String {
    format!("draft-queued-edit:{thread}:waiting-{id}")
}

/// Whether a Save changes the message: other words, other files, or an image added.
pub fn changed(before: &Before, text: &str, files: &[String], images: usize) -> bool {
    images > 0 || before.text.trim() != text.trim() || before.files != files
}

/// Whether Save can go: words or an attachment to keep, no attach still being read, no Save under way.
pub fn can_save(text: &str, attachments: usize, attaching: usize, saving: bool) -> bool {
    !saving && attaching == 0 && (!text.trim().is_empty() || attachments > 0)
}

#[cfg(test)]
#[path = "queued_edit_tests.rs"]
mod tests;
