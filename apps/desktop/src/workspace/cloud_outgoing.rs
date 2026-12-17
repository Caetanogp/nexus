//! Messages sent to a session on a cloud machine or a server that the machine has not taken yet. A send to a machine
//! that is asleep, starting or reconnecting waits for it (up to the wake's deadline), and the composer is already
//! empty: without these rows the message would show nowhere meanwhile. The queue shows them, in order, under the
//! messages the agent has (`code_dock.rs`), until the machine takes each one (`CodeEvent::Sent`) or refuses it
//! (`CodeEvent::Unsent`, which puts it back in the composer). Sends to one session go out in order (`outbox`), so
//! the oldest is the one answered.
//!
//! The machine's log can show a message before the send is answered: while it wakes, the answer waits for the whole
//! wake. The row goes as soon as the log has the message ([`Outgoing::unseen`]), so it never shows twice.

use std::collections::{HashMap, VecDeque};

use crate::code::Block;

/// The messages on their way, by session, oldest first.
#[derive(Default)]
pub(super) struct Outgoing {
    by_session: HashMap<String, VecDeque<Message>>,
}

struct Message {
    text: String,
    /// The log's last message when this one went out. None: the log had not loaded, so nothing in it can be told
    /// from an older message with the same words.
    after: Option<i64>,
}

/// The person's messages in a session's log, with the event each one is: those in the transcript and those the agent
/// has not read.
fn logged(blocks: &[Block]) -> impl Iterator<Item = (i64, &str)> {
    blocks.iter().filter_map(|block| match block {
        Block::User {
            seq, text, from: None, ..
        }
        | Block::Queued { seq, text } => Some((*seq, text.as_str())),
        _ => None,
    })
}

/// The log's last message so far; None before the log has loaded.
pub(super) fn last_logged(loaded: bool, blocks: &[Block]) -> Option<i64> {
    loaded.then(|| logged(blocks).map(|(seq, _)| seq).max().unwrap_or(-1))
}

impl Outgoing {
    /// A message went out to `session`, whose log ended at message `after` ([`last_logged`]).
    pub(super) fn sent(&mut self, session: &str, text: String, after: Option<i64>) {
        self.by_session
            .entry(session.to_string())
            .or_default()
            .push_back(Message { text, after });
    }

    /// The machine answered the oldest message to `session`: it took it, or refused it.
    pub(super) fn answered(&mut self, session: &str) {
        if let Some(waiting) = self.by_session.get_mut(session) {
            waiting.pop_front();
            if waiting.is_empty() {
                self.by_session.remove(session);
            }
        }
    }

    /// `session` is gone: nothing is on its way to it.
    pub(super) fn forget(&mut self, session: &str) {
        self.by_session.remove(session);
    }

    /// The messages still on their way to `session`, oldest first.
    pub(super) fn waiting(&self, session: &str) -> impl Iterator<Item = &str> {
        self.by_session
            .get(session)
            .into_iter()
            .flat_map(|waiting| waiting.iter().map(|message| message.text.as_str()))
    }

    /// Those of [`Self::waiting`] that `session`'s log does not show yet. Each logged message stands for one sent.
    pub(super) fn unseen(&self, session: &str, blocks: &[Block]) -> Vec<&str> {
        let mut logged: Vec<(i64, &str)> = logged(blocks).collect();
        let sent = self.by_session.get(session).into_iter().flatten();
        sent.filter(|message| {
            let seen = logged.iter().position(|(seq, text)| {
                message.after.is_some_and(|after| *seq > after) && text.trim() == message.text.trim()
            });
            seen.map(|ix| logged.remove(ix)).is_none()
        })
        .map(|message| message.text.as_str())
        .collect()
    }
}

#[cfg(test)]
#[path = "cloud_outgoing_tests.rs"]
mod view_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_wait_in_order_until_the_machine_answers_each() {
        let mut outgoing = Outgoing::default();
        outgoing.sent("s1", "first".into(), None);
        outgoing.sent("s1", "second".into(), None);
        outgoing.sent("s2", "elsewhere".into(), None);
        assert_eq!(outgoing.waiting("s1").collect::<Vec<_>>(), ["first", "second"]);
        outgoing.answered("s1");
        assert_eq!(outgoing.waiting("s1").collect::<Vec<_>>(), ["second"]);
        outgoing.answered("s1");
        assert_eq!(outgoing.waiting("s1").count(), 0);
        // An answer for a session with nothing waiting changes nothing.
        outgoing.answered("s1");
        assert_eq!(outgoing.waiting("s2").collect::<Vec<_>>(), ["elsewhere"]);
    }

    fn user(seq: i64, text: &str) -> Block {
        Block::User {
            seq,
            at: 0,
            text: text.into(),
            from: None,
            rewound: false,
            images: 0,
            image_data: Vec::new(),
        }
    }

    #[test]
    fn a_message_the_log_shows_leaves_the_queue_once() {
        let mut outgoing = Outgoing::default();
        let mut blocks = vec![user(4, "continue")];
        outgoing.sent("s1", "continue".into(), last_logged(true, &blocks));
        outgoing.sent("s1", "continue".into(), last_logged(true, &blocks));
        assert_eq!(
            outgoing.unseen("s1", &blocks).len(),
            2,
            "an older message has the same words"
        );
        blocks.push(user(9, "continue"));
        assert_eq!(
            outgoing.unseen("s1", &blocks).len(),
            1,
            "one logged message is one sent"
        );
        blocks.push(Block::Queued {
            seq: 10,
            text: "continue".into(),
        });
        assert!(outgoing.unseen("s1", &blocks).is_empty());
        assert_eq!(
            outgoing.waiting("s1").count(),
            2,
            "the send's answer still ends each one"
        );
    }

    #[test]
    fn a_message_sent_before_the_log_loaded_stays() {
        let mut outgoing = Outgoing::default();
        outgoing.sent("s1", "continue".into(), last_logged(false, &[]));
        assert_eq!(outgoing.unseen("s1", &[user(4, "continue")]), ["continue"]);
    }
}
