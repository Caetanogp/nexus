//! `inbox_read`: a session takes its waiting messages during its own turn, without waiting for the turn to end.
//!
//! The messages leave the inbox as `delivered` in one transaction that logs each one's `InboxState` (reason
//! [`PULLED`], no carrying row). So the pump, which takes only `pending` ones, never sends them again. A pulled
//! message starts no turn: each gives back the automatic turn it counted.

use serde::Serialize;

use super::BATCH;
use crate::Workbench;
use crate::event::{InboxStatus, WbEvent};
use crate::linked::OrchError;
use crate::now_ms;
use crate::store::InboxRow;

/// The reason an `InboxState` gives a message its recipient took with `inbox_read`.
pub const PULLED: &str = "pulled";

/// What `inbox_read` gave: the messages' ids, and their frame. No text when none waited.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pulled {
    pub message_ids: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl Workbench {
    /// Session `caller_id` takes up to `limit` (at most [`BATCH`]) of its own waiting messages now, oldest first.
    ///
    /// Refused: the caller's own checks (`org_mismatch`, `off`).
    pub fn read_inbox(&self, caller_id: &str, limit: Option<usize>) -> Result<Pulled, OrchError> {
        self.orchestrating_parent(caller_id)?;
        let limit = limit.unwrap_or(BATCH).clamp(1, BATCH);
        let taken: Vec<InboxRow> = self.append_atomic(|store| {
            let at = now_ms();
            let mut taken = Vec::new();
            let mut events = Vec::new();
            for row in store.inbox_pullable(caller_id, limit)? {
                if !store.inbox_set_state(row.id, InboxStatus::Pending, InboxStatus::Delivered, Some(PULLED), None)? {
                    continue;
                }
                events.push(store.append(
                    caller_id,
                    at,
                    &WbEvent::InboxState {
                        inbox_id: row.id,
                        state: InboxStatus::Delivered,
                        reason: Some(PULLED.into()),
                        delivered_seq: None,
                    },
                )?);
                taken.push(row);
            }
            Ok((taken, events))
        })?;
        if !taken.is_empty() {
            let authority = self.inbox_setup_authority(&taken);
            self.restrict_setup_input(caller_id, None, authority.as_ref());
            let mut provenance = self.setup_provenance();
            for row in &taken {
                provenance.remove(&super::Evidence::Inbox(row.id));
            }
        }
        for row in &taken {
            self.inbox_refund(row);
        }
        Ok(Pulled {
            message_ids: taken.iter().map(|row| row.id).collect(),
            text: (!taken.is_empty()).then(|| self.frame_of(&taken)),
        })
    }
}
