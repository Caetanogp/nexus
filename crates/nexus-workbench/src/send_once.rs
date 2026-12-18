//! A person's message told to its agent once per id (`wb_send`'s `messageId`).
//!
//! A sender whose answer was lost cannot know if its message arrived, so it sends it again with the same id. The id is
//! kept in `sent_messages` (store/sent_messages.rs) in the transaction that logs the message's `User` row. So an id is
//! taken exactly when its message is in the log: a send that fails before that leaves no id, and its retry goes
//! through. A host that crashes after it logs the row keeps the id too.

use crate::event::{StoredEvent, WbEvent};
use crate::{Result, Workbench, now_ms};

/// In a host's hello: its `wb_send` tells the agent once per `messageId`, so a sender may send a message again after
/// its answer was lost.
pub const FEATURE: &str = "send-once";

/// The longest message id the host keeps: a UUID fits with room to spare.
pub const MESSAGE_ID_MAX: usize = 128;

impl Workbench {
    /// Logs `user`, the person's message `message_id` to session `thread_id`, and keeps its id in the same
    /// transaction. None, logging nothing, when a send with that id was logged first.
    pub(crate) fn log_once(&self, thread_id: &str, message_id: &str, user: WbEvent) -> Result<Option<StoredEvent>> {
        self.append_atomic(|store| {
            if store.sent_seq(thread_id, message_id)?.is_some() {
                return Ok((None, Vec::new()));
            }
            let row = store.append(thread_id, now_ms(), &user)?;
            store.keep_sent(thread_id, message_id, row.seq, row.at)?;
            Ok((Some(row.clone()), vec![row]))
        })
    }

    /// Whether message `message_id` to session `thread_id` is in its log already.
    pub(crate) fn sent_before(&self, thread_id: &str, message_id: &str) -> Result<bool> {
        Ok(self.store().sent_seq(thread_id, message_id)?.is_some())
    }
}
