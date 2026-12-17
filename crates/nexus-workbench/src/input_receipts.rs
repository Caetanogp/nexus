//! Match provider receipts and settle their inputs.

use std::collections::VecDeque;

use crate::driver::InputOrigin;
use crate::event::WbEvent;
use crate::{Live, LiveState, Result, SteerSource, Workbench, steered_notices};

pub(super) enum Receipt {
    Texts(Vec<String>),
    Origins(Vec<InputOrigin>),
}

impl Workbench {
    pub(super) fn confirm_input(&self, thread_id: &str, live: &Live, receipt: Receipt) -> Result<()> {
        let (read, person_steered) = {
            let mut state = live.state();
            let LiveState {
                turns,
                steered_notices,
                unread,
                paused,
                linked_steers,
                steering,
                unreserved_steers,
                ..
            } = &mut *state;
            let turn = if *paused { None } else { turns.front_mut() };
            let exact = matches!(&receipt, Receipt::Origins(_));
            let (reads, notices) = match receipt {
                Receipt::Texts(texts) => (read_back(unread, &texts), texts),
                Receipt::Origins(origins) => {
                    let mut reads = Vec::new();
                    let mut notices = Vec::new();
                    for origin in origins {
                        match origin {
                            InputOrigin::Message(seq) => {
                                if let Some(at) = unread.iter().position(|(pending, _)| *pending == seq) {
                                    unread.remove(at);
                                    reads.push(seq);
                                }
                            }
                            InputOrigin::Notice(text) => notices.push(text),
                        }
                    }
                    (reads, notices)
                }
            };
            let watch_turn = steered_notices.taken(&notices, turn.as_deref());
            let mut person_steered = false;
            let read = reads
                .into_iter()
                .map(|seq| {
                    person_steered |= steering.remove(&seq) == Some(SteerSource::Person);
                    (seq, linked_steers.contains_key(&seq))
                })
                .collect::<Vec<_>>();
            // A text-only match can identify a person's input or a notice, but cannot consume both.
            let notice_receipts = if exact || read.is_empty() {
                notices.as_slice()
            } else {
                &[]
            };
            unreserved_steers.taken(notice_receipts, &read);
            if let Some(turn) = turn {
                turn.watch_turn |= watch_turn;
                if !read.is_empty() {
                    turn.watch_turn = false;
                    turn.spontaneous = false;
                }
            }
            (read, person_steered)
        };
        for (seq, linked) in read {
            // A receipt can arrive before the steer request's reply.
            if linked {
                self.answer_linked_steer(thread_id, live, seq, true)?;
            }
            self.append_from(thread_id, live, WbEvent::Read { seq })?;
            self.read_logged(thread_id, seq);
        }
        // A message sent into a turn that ended first (the person stopped it, or it had no step left): the
        // agent answers it in a turn of its own. That turn answers the person, so it begins as theirs, and a
        // stop's halt does not end it (`linked::halts`). A spend trip still does (`own_turn_begun`).
        if person_steered && live.state().turns.is_empty() {
            if self.person_turn_begins(thread_id) {
                self.arm_live_result_resume(thread_id, live);
            }
            self.begin_automatic_turn(thread_id, live, steered_notices::TurnCause::Ordinary)?;
            if let Some(turn) = live.state().turns.front_mut() {
                turn.person = true;
            }
        }
        Ok(())
    }
}

/// The messages an echo of `texts` stands for, taken off `unread` (`LiveState::unread`): the oldest whose text it
/// holds, and the ones right after it that it holds too (Codex's joined message). The agent reads in order, so older
/// ones it skipped never get an echo (a slash command Claude Code runs itself): they leave unconfirmed. A message of
/// only images matches an echo with no text.
pub(super) fn read_back(unread: &mut VecDeque<(i64, String)>, texts: &[String]) -> Vec<i64> {
    let holds = |text: &str| match text.trim() {
        "" => texts.iter().all(|t| t.trim().is_empty()),
        text => texts.iter().any(|t| t.trim() == text),
    };
    let Some(first) = unread.iter().position(|(_, text)| holds(text)) else {
        return vec![];
    };
    let mut end = first + 1;
    while texts.len() > 1 && end < unread.len() && holds(&unread[end].1) {
        end += 1;
    }
    unread.drain(..end).skip(first).map(|(seq, _)| seq).collect()
}
