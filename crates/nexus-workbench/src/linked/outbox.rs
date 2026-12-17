//! A session's messages to other sessions after `inbox_send` took them: rewrite or take back one that still waits in
//! the recipient's inbox (`inbox_edit`, and its alias `edit_message`), and see how far one got (`inbox_status`, and
//! its alias `message_status`).
//!
//! A message is the recipient's inbox row (`message_id`, its `InboxId`, `linked::inbox`) sent by the caller. Only the
//! session that sent it may change it, and only while it waits: the agent has not had it yet. The person's queue
//! controls never reach it.

use serde::Serialize;

use super::results::{FORGED, RESULTS_HEADER};
use super::{MAX_PROMPT, OrchCode, OrchError, refuse};
use crate::Workbench;
use crate::event::{InboxRelation, InboxStatus, WbEvent};
use crate::store::{InboxRow, ThreadRecord};

/// How far a message got (`message_status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageProgress {
    /// It waits in the recipient's inbox or for a steer to be confirmed.
    Queued,
    /// The recipient's agent has it.
    Delivered,
    /// The recipient's agent confirmed it read it.
    Read,
    /// The sender took it back before the agent had it.
    Cancelled,
    /// Nobody took it in time, or the recipient was archived. Its sender got a notice.
    Expired,
}

/// How far a message got, as `inbox_status` says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InboxReport {
    pub state: InboxStatus,
    /// Why it was cancelled or expired, or `pulled` when its recipient read it with `inbox_read`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A change to a waiting message (`edit_message`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageEdit {
    Rewrite(String),
    Cancel,
}

impl Workbench {
    /// Rewrites, or takes back, message `message_id` that `caller_id` sent session `target_id`, while it still waits
    /// in that session's inbox. A cancelled message gives back the automatic turn it counted.
    ///
    /// Refused: the caller's own checks (`org_mismatch`, `off`); not a message this session sent (`not_your_session`);
    /// one the agent already has, or bad text (`bad_input`).
    pub fn edit_message(
        &self,
        caller_id: &str,
        target_id: &str,
        message_id: i64,
        edit: MessageEdit,
    ) -> Result<(), OrchError> {
        self.edit_message_with_setup(caller_id, target_id, message_id, edit, None)
    }

    pub(crate) fn edit_message_with_setup(
        &self,
        caller_id: &str,
        target_id: &str,
        message_id: i64,
        edit: MessageEdit,
        origin: Option<&crate::app_actions::setup_rights::Origin>,
    ) -> Result<(), OrchError> {
        let caller = self.orchestrating_parent(caller_id)?;
        self.message_target(&caller, target_id)?;
        let row = self.sent_by(caller_id, target_id, message_id)?;
        let changed = match edit {
            MessageEdit::Rewrite(text) => {
                let text = text.trim();
                if text.is_empty() || text.chars().count() > MAX_PROMPT {
                    return refuse(
                        OrchCode::BadInput,
                        format!("A message has 1 to {MAX_PROMPT} characters."),
                    );
                }
                if text.starts_with(RESULTS_HEADER) {
                    return refuse(OrchCode::BadInput, FORGED);
                }
                let authority = origin.and_then(|origin| origin.current_authority(self, caller_id));
                self.inbox_rewrite(&row, text, authority.as_ref())?
            }
            MessageEdit::Cancel => self.inbox_cancel(&row)?,
        };
        if changed {
            Ok(())
        } else if steer_in_flight(&row) || self.reader().inbox_row(row.id)?.as_ref().is_some_and(steer_in_flight) {
            refuse(
                OrchCode::BadInput,
                "A steer is in flight for this message. Wait for the agent to confirm it.",
            )
        } else {
            refuse(
                OrchCode::BadInput,
                "That message is no longer waiting: the agent already has it, or it was cancelled or expired.",
            )
        }
    }

    /// How far message `message_id`, which `caller_id` sent session `target_id`, got.
    ///
    /// Refused: the caller's own checks (`org_mismatch`, `off`); not a message this session sent (`not_your_session`).
    pub fn message_status(
        &self,
        caller_id: &str,
        target_id: &str,
        message_id: i64,
    ) -> Result<MessageProgress, OrchError> {
        let (row, read) = self.sent_and_read(caller_id, target_id, message_id)?;
        Ok(progress(row.state, read))
    }

    /// `inbox_status`: [`Workbench::message_status`] in the inbox's words, with why the message ended, if it did.
    pub fn inbox_status(&self, caller_id: &str, target_id: &str, message_id: i64) -> Result<InboxReport, OrchError> {
        let (row, read) = self.sent_and_read(caller_id, target_id, message_id)?;
        Ok(InboxReport {
            state: if read { InboxStatus::Read } else { row.state },
            reason: row.reason,
        })
    }

    /// The message, checked as the caller's, and whether its recipient's agent confirmed the row that carried it.
    fn sent_and_read(&self, caller_id: &str, target_id: &str, message_id: i64) -> Result<(InboxRow, bool), OrchError> {
        let caller = self.orchestrating_parent(caller_id)?;
        self.message_target(&caller, target_id)?;
        let row = self.sent_by(caller_id, target_id, message_id)?;
        let read = match row.delivered_seq {
            Some(seq) if row.state == InboxStatus::Delivered => self
                .reader()
                .events_after(target_id, seq)?
                .iter()
                .any(|stored| matches!(stored.event, WbEvent::Read { seq: read } if read == seq)),
            _ => false,
        };
        Ok((row, read))
    }

    /// The session `target_id` the caller may reach: its direct child, or a peer it may message.
    fn message_target(&self, caller: &ThreadRecord, target_id: &str) -> Result<ThreadRecord, OrchError> {
        match self.direct_child(&caller.summary.id, target_id) {
            Ok(child) => Ok(child),
            Err(_) => self.other_session(caller, target_id),
        }
    }

    /// Inbox message `message_id` of session `target_id`, refused unless `caller_id` sent it. Nexus's notices are
    /// nobody's to change.
    fn sent_by(&self, caller_id: &str, target_id: &str, message_id: i64) -> Result<InboxRow, OrchError> {
        match self.reader().inbox_row(message_id)? {
            Some(row)
                if row.thread_id == target_id
                    && row.sender_id == caller_id
                    && row.relation != InboxRelation::Notice =>
            {
                Ok(row)
            }
            _ => refuse(
                OrchCode::NotYourSession,
                "That message is not one this session sent to that session.",
            ),
        }
    }
}

fn steer_in_flight(row: &InboxRow) -> bool {
    row.state == InboxStatus::Pending && row.delivered_seq.is_some()
}

/// What `message_status` says for an inbox message in `state`; `read`: its agent confirmed the row that carried it.
fn progress(state: InboxStatus, read: bool) -> MessageProgress {
    match state {
        InboxStatus::Pending => MessageProgress::Queued,
        InboxStatus::Delivered if read => MessageProgress::Read,
        InboxStatus::Delivered => MessageProgress::Delivered,
        InboxStatus::Read => MessageProgress::Read,
        InboxStatus::Cancelled => MessageProgress::Cancelled,
        InboxStatus::Expired => MessageProgress::Expired,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_follows_the_inbox_state() {
        assert_eq!(progress(InboxStatus::Pending, false), MessageProgress::Queued);
        assert_eq!(progress(InboxStatus::Delivered, false), MessageProgress::Delivered);
        assert_eq!(progress(InboxStatus::Delivered, true), MessageProgress::Read);
        assert_eq!(progress(InboxStatus::Read, false), MessageProgress::Read);
        assert_eq!(progress(InboxStatus::Cancelled, false), MessageProgress::Cancelled);
        assert_eq!(progress(InboxStatus::Expired, false), MessageProgress::Expired);
        assert_eq!(
            serde_json::to_value(MessageProgress::Expired).expect("json"),
            serde_json::json!("expired")
        );
    }
}
