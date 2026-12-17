//! Messages sent to a session on a cloud machine or a server that the machine has not taken yet. A send to a machine
//! that is asleep, starting or reconnecting waits for it (up to the wake's deadline), and the composer is already
//! empty: without them the message would show nowhere meanwhile. Each one shows until the machine takes it
//! (`CodeEvent::Sent`) or refuses it (`CodeEvent::Unsent`, which puts it back in the composer). Sends to one session go
//! out in order (`outbox`), so the oldest is the one answered.
//!
//! Where one shows is decided once, when it is sent ([`Outgoing::place_for`]), so it never moves while it waits
//! (design page "Cloud session: send into the transcript"):
//! - [`Place::Transcript`]: nothing runs and nothing else is on its way, so the message starts the next turn. It shows
//!   in the transcript at once, with one check: Nexus has it, the agent doesn't yet (`code_view.rs`).
//! - [`Place::Queue`]: a turn runs or another message is ahead of it. It waits on the composer, "On queue", as a message
//!   sent during a turn does (`code_dock.rs`).
//!
//! The machine's log can show a message before the send is answered: while it wakes, the answer waits for the whole
//! wake. The message goes as soon as the log has it ([`Outgoing::unseen`]), so it never shows twice. The log's own
//! message takes its place: at the transcript's end, or as the machine's queued row.

use std::collections::{HashMap, VecDeque};

use crate::code::Block;

/// What the one-check receipt of a message on its way says, and its tooltip.
pub(super) const WAITING_WORDS: &str = "Waiting for the machine";
pub(super) const NOT_READ_YET: &str = "The machine is starting. The message goes to the session once it is up.";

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
    place: Place,
}

/// Where a message on its way shows until the log has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// At the transcript's end, with one check: it starts the next turn.
    Transcript,
    /// On the composer, "On queue": it waits behind a running turn or another message.
    Queue,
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
    /// Where a message to `session` sent now shows: in the transcript when no turn runs (`running`) and no other
    /// message is on its way, else on the queue.
    pub(super) fn place_for(&self, session: &str, running: bool) -> Place {
        if running || self.waiting(session).next().is_some() {
            Place::Queue
        } else {
            Place::Transcript
        }
    }

    /// A message went out to `session`, whose log ended at message `after` ([`last_logged`]). It shows at `place`
    /// until the log has it.
    pub(super) fn sent(&mut self, session: &str, text: String, after: Option<i64>, place: Place) {
        self.by_session
            .entry(session.to_string())
            .or_default()
            .push_back(Message { text, after, place });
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

    /// Those of [`Self::waiting`] that `session`'s log does not show yet, each with where it shows. Each logged message
    /// stands for one sent.
    pub(super) fn unseen(&self, session: &str, blocks: &[Block]) -> Vec<(&str, Place)> {
        let mut logged: Vec<(i64, &str)> = logged(blocks).collect();
        let sent = self.by_session.get(session).into_iter().flatten();
        sent.filter(|message| {
            let seen = logged.iter().position(|(seq, text)| {
                message.after.is_some_and(|after| *seq > after) && text.trim() == message.text.trim()
            });
            seen.map(|ix| logged.remove(ix)).is_none()
        })
        .map(|message| (message.text.as_str(), message.place))
        .collect()
    }

    /// Those of [`Self::unseen`] that show at `place`.
    pub(super) fn unseen_at(&self, session: &str, blocks: &[Block], place: Place) -> Vec<&str> {
        self.unseen(session, blocks)
            .into_iter()
            .filter(|(_, at)| *at == place)
            .map(|(text, _)| text)
            .collect()
    }
}

#[cfg(test)]
#[path = "cloud_outgoing_tests.rs"]
mod view_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const Q: Place = Place::Queue;

    #[test]
    fn messages_wait_in_order_until_the_machine_answers_each() {
        let mut outgoing = Outgoing::default();
        outgoing.sent("s1", "first".into(), None, Place::Transcript);
        outgoing.sent("s1", "second".into(), None, Q);
        outgoing.sent("s2", "elsewhere".into(), None, Place::Transcript);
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
        outgoing.sent("s1", "continue".into(), last_logged(true, &blocks), Q);
        outgoing.sent("s1", "continue".into(), last_logged(true, &blocks), Q);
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
        outgoing.sent("s1", "continue".into(), last_logged(false, &[]), Q);
        assert_eq!(outgoing.unseen("s1", &[user(4, "continue")]), [("continue", Q)]);
    }

    /// The first message to an idle session starts its turn, so it shows in the transcript. One sent during a turn, or
    /// behind another message on its way, waits on the composer.
    #[test]
    fn only_a_message_that_starts_the_turn_shows_in_the_transcript() {
        let mut outgoing = Outgoing::default();
        assert_eq!(outgoing.place_for("s1", false), Place::Transcript);
        assert_eq!(outgoing.place_for("s1", true), Q, "a turn runs");
        outgoing.sent("s1", "first".into(), None, Place::Transcript);
        assert_eq!(outgoing.place_for("s1", false), Q, "another is ahead of it");
        assert_eq!(
            outgoing.place_for("s2", false),
            Place::Transcript,
            "each session on its own"
        );
        outgoing.sent("s1", "second".into(), None, Q);
        assert_eq!(outgoing.unseen_at("s1", &[], Place::Transcript), ["first"]);
        assert_eq!(outgoing.unseen_at("s1", &[], Q), ["second"]);
        // Its place stays once sent: the first answered, the second still waits on the composer.
        outgoing.answered("s1");
        assert!(outgoing.unseen_at("s1", &[], Place::Transcript).is_empty());
        assert_eq!(outgoing.unseen_at("s1", &[], Q), ["second"]);
    }
}
