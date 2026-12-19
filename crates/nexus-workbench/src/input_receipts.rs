//! Match provider receipts and settle their inputs.

use std::collections::{HashMap, VecDeque};

use crate::driver::InputOrigin;
use crate::event::WbEvent;
use crate::{Live, LiveState, Result, SteerSource, Workbench, steered_notices};

pub(super) enum Receipt {
    Texts(Vec<String>),
    Origins(Vec<InputOrigin>),
}

impl Receipt {
    fn split(
        self,
        unread: &mut VecDeque<(i64, String)>,
        steering: &HashMap<i64, SteerSource>,
    ) -> (Vec<i64>, Vec<String>) {
        match self {
            Self::Texts(texts) => split_text_receipt(unread, steering, texts),
            Self::Origins(origins) => {
                let mut reads = Vec::new();
                let mut notices = Vec::new();
                for origin in origins {
                    match origin {
                        InputOrigin::Message(seq) => {
                            if let Some(index) = unread.iter().position(|(pending, _)| *pending == seq) {
                                unread.remove(index);
                                reads.push(seq);
                            } else if steering.contains_key(&seq) && !reads.contains(&seq) {
                                // A later legacy echo may have skipped this unread steer.
                                reads.push(seq);
                            }
                        }
                        InputOrigin::Notice(text) => notices.push(text),
                    }
                }
                (reads, notices)
            }
        }
    }
}

impl Workbench {
    pub(super) fn confirm_input(&self, thread_id: &str, live: &Live, receipt: Receipt) -> Result<()> {
        let (read, person_steered) = {
            let mut protocol = matches!(&receipt, Receipt::Texts(_)).then(|| live.protocol());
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
            let (reads, notices) = receipt.split(unread, steering);
            if let Some(protocol) = &mut protocol
                && !reads.is_empty()
            {
                protocol.text_receipt(&reads);
            }
            let watch_turn = steered_notices.taken(&notices, turn.as_deref());
            let mut person_steered = false;
            let read = reads
                .into_iter()
                .map(|seq| {
                    person_steered |= steering.remove(&seq) == Some(SteerSource::Person);
                    (seq, linked_steers.contains_key(&seq))
                })
                .collect::<Vec<_>>();
            unreserved_steers.taken(&notices, &read);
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

/// Match an unread message in a text echo and consecutive matches in a joined echo.
/// Prefer a prompt over an earlier steer with identical text. Keep the steer for its own receipt.
/// Drop older messages the agent skipped, such as slash commands it handled itself.
/// An image-only message matches an echo with no text.
/// Each matched message takes one echo part. Pass the rest to the notice trackers.
fn split_text_receipt(
    unread: &mut VecDeque<(i64, String)>,
    steering: &HashMap<i64, SteerSource>,
    mut texts: Vec<String>,
) -> (Vec<i64>, Vec<String>) {
    let joined = texts.len() > 1;
    let image_only = texts.iter().all(|part| part.trim().is_empty());
    let take_part = |texts: &mut Vec<String>, text: &str| {
        let text = text.trim();
        if text.is_empty() && !image_only {
            return false;
        }
        if let Some(index) = texts.iter().position(|part| part.trim() == text) {
            texts.remove(index);
            return true;
        }
        text.is_empty() && texts.is_empty()
    };

    let Some(oldest) = unread.iter().position(|(_, text)| take_part(&mut texts, text)) else {
        return (vec![], texts);
    };
    let (seq, original) = &unread[oldest];
    let prompt = if steering.contains_key(seq) {
        unread
            .iter()
            .enumerate()
            .skip(oldest + 1)
            .find_map(|(index, (seq, text))| {
                (text.trim() == original.trim() && !steering.contains_key(seq)).then_some(index)
            })
    } else {
        None
    };
    let first = prompt.unwrap_or(oldest);
    let preserved_text = prompt.map(|_| original.trim().to_owned());
    let mut end = first + 1;
    while joined && !texts.is_empty() && unread.get(end).is_some_and(|(_, text)| take_part(&mut texts, text)) {
        end += 1;
    }
    let reads = unread.drain(first..end).map(|(seq, _)| seq).collect();
    let preserved: Vec<_> = unread
        .drain(..first)
        .filter(|(seq, text)| preserved_text.as_deref() == Some(text.trim()) && steering.contains_key(seq))
        .collect();
    for steer in preserved.into_iter().rev() {
        unread.push_front(steer);
    }
    (reads, texts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_echo_confirms_the_message_it_holds() {
        let read = |unread: &mut VecDeque<_>, parts: &[&str]| {
            split_text_receipt(
                unread,
                &HashMap::new(),
                parts.iter().map(|part| part.to_string()).collect(),
            )
            .0
        };
        let mut unread: VecDeque<(i64, String)> = [(3, "fix it".into()), (5, "yes".into()), (7, "yes".into())].into();
        // Each echo confirms one message, oldest first, even when two say the same.
        assert_eq!(read(&mut unread, &["fix it"]), [3]);
        assert_eq!(read(&mut unread, &["yes"]), [5]);
        assert_eq!(read(&mut unread, &["yes"]), [7]);
        assert!(unread.is_empty());
        // An echo of nothing we sent confirms nothing.
        let mut unread: VecDeque<(i64, String)> = [(2, "a".into())].into();
        assert!(read(&mut unread, &["something else"]).is_empty());
        assert_eq!(unread.len(), 1);
        // Codex joins a message into the one before: one echo, both read.
        let mut unread: VecDeque<(i64, String)> = [(2, "one".into()), (4, "two".into()), (6, "three".into())].into();
        assert_eq!(read(&mut unread, &["one", "two"]), [2, 4]);
        // One the agent skipped without an echo leaves unconfirmed.
        let mut unread: VecDeque<(i64, String)> = [(2, "/compact".into()), (4, "go on".into())].into();
        assert_eq!(read(&mut unread, &["go on"]), [4]);
        assert!(unread.is_empty());
        // A message of only images matches an echo with no text.
        let mut unread: VecDeque<(i64, String)> = [(2, String::new()), (4, "and this".into())].into();
        assert_eq!(read(&mut unread, &[]), [2]);
    }

    #[test]
    fn a_second_identical_echo_part_remains_for_a_notice() {
        let mut unread = [(1, "same".into())].into();
        let (read, remaining) = split_text_receipt(&mut unread, &HashMap::new(), vec!["same".into(), "same".into()]);
        assert_eq!(read, [1]);
        assert_eq!(remaining, ["same"]);
        assert!(unread.is_empty());
    }

    #[test]
    fn consecutive_messages_cannot_share_an_echo_part() {
        let mut unread = [(1, "same".into()), (2, "same".into()), (3, "other".into())].into();
        let (read, remaining) = split_text_receipt(&mut unread, &HashMap::new(), vec!["same".into(), "other".into()]);
        assert_eq!(read, [1]);
        assert_eq!(remaining, ["other"]);
        assert_eq!(unread, [(2, String::from("same")), (3, String::from("other"))]);
    }
}
