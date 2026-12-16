//! The agent inbox's events, folded into transcript blocks (`Block::Inbox`). `InboxSent` makes a message, `InboxEdited`
//! rewrites it, and `InboxState` moves it on. Where it sits follows its last state:
//!
//! - pending: pinned after every other block, in inbox id order;
//! - delivered or read: at the `User` row that carried it (`delivered_seq`), which draws nothing itself;
//! - cancelled or expired: at that `InboxState` event.
//!
//! [`read_blocks`](super::read_blocks) asks [`InboxFold::take_at`] at each event and [`InboxFold::into_pinned`] at the end.

use std::collections::{BTreeMap, HashMap};

use nexus_workbench::event::{InboxStatus, WbEvent};

use super::Block;
use crate::models::inbox_message::InboxMessage;

/// The inbox messages of one page of events, by where they go.
#[derive(Default)]
pub(super) struct InboxFold {
    /// The messages that sit at an event, by its seq, in inbox id order.
    at: BTreeMap<i64, Vec<InboxMessage>>,
    /// The waiting messages, in inbox id order, with their `InboxSent` event.
    pinned: Vec<(i64, InboxMessage)>,
}

impl InboxFold {
    /// Read every inbox event of `events` (oldest first) once, before the blocks are placed.
    pub(super) fn of(events: &[(i64, i64, WbEvent)]) -> InboxFold {
        let mut messages: BTreeMap<i64, (i64, InboxMessage)> = BTreeMap::new();
        // The carrying `User` rows, and whether a turn ran as each was logged.
        let mut carriers: HashMap<i64, bool> = HashMap::new();
        // Each message's carrying row, and the event of its last state.
        let mut delivered: HashMap<i64, Option<i64>> = HashMap::new();
        let mut state_seq: HashMap<i64, i64> = HashMap::new();
        let mut running = false;
        for (seq, at, event) in events {
            match event {
                WbEvent::TurnStart { .. } => running = true,
                WbEvent::TurnEnd { .. } => running = false,
                WbEvent::User { inbox_ids, .. } if !inbox_ids.is_empty() => {
                    carriers.insert(*seq, running);
                }
                WbEvent::InboxSent {
                    inbox_id,
                    from,
                    relation,
                    text,
                    at: sent,
                    agent,
                } => {
                    let sent = if *sent > 0 { *sent } else { *at };
                    let message = InboxMessage {
                        inbox_id: *inbox_id,
                        from: from.clone(),
                        agent: *agent,
                        relation: *relation,
                        text: text.clone(),
                        at: sent,
                        state: InboxStatus::Pending,
                        reason: None,
                        edited: false,
                        state_at: sent,
                        anchor: None,
                        during_turn: false,
                    };
                    messages.insert(*inbox_id, (*seq, message));
                }
                WbEvent::InboxEdited { inbox_id, text } => {
                    if let Some((_, message)) = messages.get_mut(inbox_id) {
                        message.text = text.clone();
                        message.edited = true;
                    }
                }
                WbEvent::InboxState {
                    inbox_id,
                    state,
                    reason,
                    delivered_seq,
                } => {
                    let Some((_, message)) = messages.get_mut(inbox_id) else {
                        continue;
                    };
                    message.state = *state;
                    message.reason = reason.clone();
                    message.state_at = *at;
                    state_seq.insert(*inbox_id, *seq);
                    match state {
                        InboxStatus::Pending => {
                            delivered.remove(inbox_id);
                        }
                        // A read keeps the row that carried it.
                        InboxStatus::Delivered => {
                            delivered.insert(*inbox_id, *delivered_seq);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        let mut fold = InboxFold::default();
        for (id, (sent_seq, mut message)) in messages {
            let last = state_seq.get(&id).copied().unwrap_or(sent_seq);
            match message.state {
                InboxStatus::Pending => {
                    fold.pinned.push((sent_seq, message));
                    continue;
                }
                InboxStatus::Delivered | InboxStatus::Read => {
                    match delivered.get(&id).copied().flatten() {
                        // Its carrying row is in this page: it sits there, and the turn it starts follows.
                        Some(row) if carriers.contains_key(&row) => {
                            message.during_turn = carriers[&row];
                            message.anchor = Some(row);
                        }
                        // The agent pulled it mid-turn, or the row is out of this page: at its state's event.
                        carried => {
                            message.during_turn = carried.is_none();
                            message.anchor = Some(last);
                        }
                    }
                }
                InboxStatus::Cancelled | InboxStatus::Expired => message.anchor = Some(last),
            }
            if let Some(anchor) = message.anchor {
                fold.at.entry(anchor).or_default().push(message);
            }
        }
        fold
    }

    /// The blocks that sit at event `seq`, in inbox id order; each is given once.
    pub(super) fn take_at(&mut self, seq: i64) -> Vec<(i64, Block)> {
        self.at
            .remove(&seq)
            .unwrap_or_default()
            .into_iter()
            .map(|message| (seq, Block::Inbox(Box::new(message))))
            .collect()
    }

    /// The waiting messages, pinned after every other block in inbox id order, then any whose event was not read.
    pub(super) fn into_pinned(self) -> Vec<(i64, Block)> {
        let stray = self
            .at
            .into_iter()
            .flat_map(|(seq, messages)| messages.into_iter().map(move |message| (seq, message)));
        self.pinned
            .into_iter()
            .chain(stray)
            .map(|(seq, message)| (seq, Block::Inbox(Box::new(message))))
            .collect()
    }
}

#[cfg(test)]
#[path = "inbox_fold_tests.rs"]
mod tests;
