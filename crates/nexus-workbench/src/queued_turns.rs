//! The person's messages the agent has not been given yet, kept across a host restart.
//!
//! A message waits for its agent in `LiveState::turns`, which a host restart loses. So each of the person's messages
//! is also owed in the `queued_turns` table (store/queued_turns.rs), written in the transaction that logs its `User`
//! row ([`Workbench::log_person`]). It stays owed until one event settles it:
//!
//! - `QueueDelivered`: the agent was given a message that waited behind another turn. A message that starts a turn at
//!   once needs no event: its `TurnStart` follows it.
//! - `QueueDropped`: the run ended before the agent was given it, and nothing sends it again.
//! - `QueueCancel`: the person took it back.
//!
//! The store settles the row when it logs any of the three (`Store::append`), so the log and the table agree. A host
//! that stops for an update or a restart keeps its owed messages. Its next start queues them again behind the resumed
//! turn ([`Workbench::resume_cut_turns`]), or drops them where a cut turn would not resume.

use std::collections::HashSet;

use crate::driver::Say;
use crate::event::{StoredEvent, WbEvent};
use crate::{Result, StartTurn, Workbench, now_ms};

impl Workbench {
    /// Logs `user`, the person's message to session `thread_id`, and owes it to the agent in the same transaction.
    /// With `message_id`, keeps that id too ([`crate::send_once`]): None, logging nothing, when a send with that id
    /// was logged first.
    pub(crate) fn log_person(
        &self,
        thread_id: &str,
        message_id: Option<&str>,
        user: WbEvent,
    ) -> Result<Option<StoredEvent>> {
        self.append_atomic(|store| {
            if let Some(id) = message_id
                && store.sent_seq(thread_id, id)?.is_some()
            {
                return Ok((None, Vec::new()));
            }
            let row = store.append(thread_id, now_ms(), &user)?;
            if let Some(id) = message_id {
                store.keep_sent(thread_id, id, row.seq, row.at)?;
            }
            store.owe_turn(thread_id, row.seq, row.at)?;
            Ok((Some(row.clone()), vec![row]))
        })
    }

    /// The agent was just given message `seq`. A message that `waited` behind another turn logs `QueueDelivered`.
    pub(crate) fn give_owed(&self, thread_id: &str, seq: i64, waited: bool) -> Result<()> {
        self.append_atomic(|store| {
            if !store.settle_turn(thread_id, seq)? || !waited {
                return Ok(((), Vec::new()));
            }
            let row = store.append(thread_id, now_ms(), &WbEvent::QueueDelivered { seq })?;
            Ok(((), vec![row]))
        })
    }

    /// Logs `QueueDropped` for each of `seqs` still owed: the agent will not be given it. How many it dropped.
    pub(crate) fn drop_owed(&self, thread_id: &str, seqs: &[i64]) -> Result<usize> {
        self.append_atomic(|store| {
            let mut rows = Vec::new();
            for &seq in seqs {
                if store.settle_turn(thread_id, seq)? {
                    rows.push(store.append(thread_id, now_ms(), &WbEvent::QueueDropped { seq })?);
                }
            }
            Ok((rows.len(), rows))
        })
    }

    /// Which of `seqs` are still owed to the agent of session `thread_id`.
    pub(crate) fn owed_among(&self, thread_id: &str, seqs: &[i64]) -> Result<Vec<i64>> {
        let owed: HashSet<i64> = self
            .store()
            .owed_turns()?
            .into_iter()
            .filter(|(thread, _)| thread == thread_id)
            .flat_map(|(_, owed)| owed.into_iter().map(|(seq, _)| seq))
            .collect();
        Ok(seqs.iter().copied().filter(|seq| owed.contains(seq)).collect())
    }

    /// Gives the person's logged message `seq` to the session's agent again, with the words of its last `QueueEdit`:
    /// it waits behind the turn under way, as a message sent now would. False when `seq` is not the person's message.
    pub(crate) async fn send_again(&self, thread_id: &str, seq: i64) -> Result<bool> {
        let events = self.reader().events_after(thread_id, seq - 1)?;
        let Some((text, images)) = person_message(&events, seq) else {
            return Ok(false);
        };
        let record = self.record(thread_id)?;
        self.start(record, Say::User { text, images }, seq, StartTurn::PERSON, 0, None)
            .await
    }
}

/// The text and images of the person's message `seq` in `events` (from that row on), as its last `QueueEdit` left it.
fn person_message(events: &[StoredEvent], seq: i64) -> Option<(String, Vec<crate::event::Image>)> {
    let mut found = None;
    for stored in events {
        match &stored.event {
            WbEvent::User {
                text,
                images,
                from: None,
                ..
            } if stored.seq == seq => found = Some((text.clone(), images.clone())),
            WbEvent::QueueEdit { seq: edited, text } if *edited == seq => {
                if let Some((words, _)) = &mut found {
                    *words = text.clone();
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seq: i64, event: WbEvent) -> StoredEvent {
        StoredEvent {
            thread_id: "t".into(),
            seq,
            at: seq,
            event,
        }
    }

    /// A message the person rewrote while it waited goes again with its new words.
    #[test]
    fn a_message_sent_again_has_its_last_edit() {
        let user = WbEvent::User {
            text: "first".into(),
            images: vec![],
            from: None,
            inbox_ids: vec![],
        };
        let events = [
            at(3, user),
            at(
                4,
                WbEvent::QueueEdit {
                    seq: 3,
                    text: "second".into(),
                },
            ),
            at(
                5,
                WbEvent::QueueEdit {
                    seq: 9,
                    text: "other".into(),
                },
            ),
        ];
        assert_eq!(
            person_message(&events, 3).map(|(text, _)| text).as_deref(),
            Some("second")
        );
        assert_eq!(person_message(&events, 4), None, "not a message");
    }
}
