use super::InboxId;
use crate::event::{InboxStatus, StoredEvent, WbEvent};
use crate::turn_error::TurnError;
use crate::{Workbench, now_ms};

impl Workbench {
    /// Reserves a pending inbox message for a steer until the agent confirms admission.
    pub(crate) fn claim_inbox_steer(&self, thread_id: &str, user: WbEvent, id: InboxId) -> crate::Result<StoredEvent> {
        self.append_atomic(|store| {
            let row = store.append(thread_id, now_ms(), &user)?;
            if !store.inbox_claim_steer(id.0, row.seq)? {
                return Err(TurnError::Stale.to_string());
            }
            Ok((row.clone(), vec![row]))
        })
    }

    pub(crate) fn settle_inbox_steer(&self, thread_id: &str, id: InboxId, taken: bool) -> crate::Result<()> {
        self.append_atomic(|store| {
            let Some(row) = store.inbox_row(id.0)? else {
                return Ok(((), Vec::new()));
            };
            let Some(seq) = row.delivered_seq.filter(|_| row.state == InboxStatus::Pending) else {
                return Ok(((), Vec::new()));
            };
            store.inbox_settle_steer(id.0, seq, taken)?;
            let mut events = Vec::new();
            let event = if taken {
                events.push(store.append(thread_id, now_ms(), &WbEvent::QueueSteer { seq })?);
                WbEvent::InboxState {
                    inbox_id: id.0,
                    state: InboxStatus::Delivered,
                    reason: None,
                    delivered_seq: Some(seq),
                }
            } else {
                WbEvent::QueueCancel { seq }
            };
            events.push(store.append(thread_id, now_ms(), &event)?);
            Ok(((), events))
        })
    }

    /// At startup, a stopped runtime can no longer answer. Keep carriers with read receipts.
    pub(super) fn recover_inbox_steers(&self) -> crate::Result<()> {
        let rows = self.store().inbox_steer_claims()?;
        for row in rows {
            let Some(seq) = row.delivered_seq else { continue };
            let read = self
                .reader()
                .events_after(&row.thread_id, seq)?
                .iter()
                .any(|stored| matches!(stored.event, WbEvent::Read { seq: read } if read == seq));
            self.settle_inbox_steer(&row.thread_id, InboxId(row.id), read)?;
        }
        Ok(())
    }
}
