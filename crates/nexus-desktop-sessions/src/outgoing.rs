//! The outbox: messages sent to a session on a cloud machine, by the id their sends carry
//! ([`crate::send_once::new_id`]). A send to a machine that is asleep, starting or reconnecting waits for it (up to the
//! wake's deadline), and the composer is already empty: without the outbox the message would show nowhere meanwhile.
//!
//! The cloud sessions' model (`session_model.rs`) owns the outbox and is the only one that changes it. Each message
//! goes through two steps:
//! - [`Delivery::Sending`]: the machine has not answered it. The queue shows it, in order, under the messages the agent
//!   has, until the machine takes it (`CodeEvent::Sent`) or refuses it (`CodeEvent::Unsent`, which puts it back in the
//!   composer and ends it here).
//! - [`Delivery::Taken`]: the machine took it, and the session works until its own state shows the message: a list
//!   read has the session, or the machine sleeps again.
//!
//! An answer names its message's id, so it ends that message only, whatever else went to the session meanwhile: a
//! Continue button's send, or another window's.
//!
//! Where one shows is decided once, when it is sent ([`Outgoing::place_for`]), so it never moves while it waits
//! (design page "Cloud session: send into the transcript"):
//! - [`Place::Transcript`]: nothing runs and nothing else is on its way, so the message starts the next turn. It shows
//!   in the transcript at once, with one check: Nexus has it, the agent doesn't yet.
//! - [`Place::Queue`]: a turn runs or another message is ahead of it. It waits on the composer, "On queue", as a message
//!   sent during a turn does.
//!
//! The machine's log can show a message before the send is answered: while it wakes, the answer waits for the whole
//! wake. The row goes as soon as the log has the message ([`Outgoing::unseen`]), so it never shows twice. The log's
//! own message takes its place: at the transcript's end, or as the machine's queued row.
//!
//! Messages sent behind one on its way stay on this computer until nothing is on its way (`held_back.rs`).

use crate::code::Block;

/// The messages sent to cloud sessions that their sessions do not show yet, in the order they went.
#[derive(Default)]
pub struct Outgoing {
    messages: Vec<Message>,
}

/// One message sent to a cloud session.
#[derive(Debug, Clone)]
pub(crate) struct Message {
    /// The id its sends carry, which the machine's answer names.
    pub id: String,
    /// The id the message was sent with.
    pub session: String,
    /// The cloud machine the session runs on.
    pub machine: String,
    pub text: String,
    /// The log's last message when this one went out. None: the log had not loaded, so nothing in it can be told
    /// from an older message with the same words.
    pub after: Option<i64>,
    pub place: Place,
    pub delivery: Delivery,
}

/// Where a message to a session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// On its way: the machine has not taken it. It may be waking or connecting.
    Sending,
    /// The machine took it. The session's own state shows it once a list read has the session.
    Taken,
}

/// Where a message on its way shows until the log has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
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
pub fn last_logged(loaded: bool, blocks: &[Block]) -> Option<i64> {
    loaded.then(|| logged(blocks).map(|(seq, _)| seq).max().unwrap_or(-1))
}

impl Outgoing {
    pub(crate) fn push(&mut self, message: Message) {
        self.messages.push(message);
    }

    /// The machine took message `id`. An answer to a message that never went through the outbox changes nothing.
    pub(crate) fn taken(&mut self, id: &str) {
        if let Some(message) = self.messages.iter_mut().find(|message| message.id == id) {
            message.delivery = Delivery::Taken;
        }
    }

    /// Keep only the messages `keep` returns true for.
    pub(crate) fn retain(&mut self, keep: impl FnMut(&Message) -> bool) {
        self.messages.retain(keep);
    }

    /// Where a message to `session` sent now shows: in the transcript when no turn runs (`running`) and no other
    /// message is on its way, else on the queue.
    pub fn place_for(&self, session: &str, running: bool) -> Place {
        if running || self.waiting(session).next().is_some() {
            Place::Queue
        } else {
            Place::Transcript
        }
    }

    /// Whether a message to `session` is on its way, or taken and not shown in its state yet: it works meanwhile.
    pub fn delivering(&self, session: &str) -> bool {
        self.messages.iter().any(|message| message.session == session)
    }

    /// The sessions of [`Self::delivering`], by the id each message was sent with.
    pub fn sessions(&self) -> impl Iterator<Item = &str> {
        self.messages.iter().map(|message| message.session.as_str())
    }

    fn on_its_way<'a>(&'a self, session: &'a str) -> impl Iterator<Item = &'a Message> {
        self.messages
            .iter()
            .filter(move |message| message.session == session && message.delivery == Delivery::Sending)
    }

    /// The messages still on their way to `session`, oldest first.
    pub fn waiting<'a>(&'a self, session: &'a str) -> impl Iterator<Item = &'a str> {
        self.on_its_way(session).map(|message| message.text.as_str())
    }

    /// Those of [`Self::waiting`] that `session`'s log does not show yet, each with where it shows. Each logged message
    /// stands for one sent.
    pub fn unseen(&self, session: &str, blocks: &[Block]) -> Vec<(&str, Place)> {
        let mut logged: Vec<(i64, &str)> = logged(blocks).collect();
        self.on_its_way(session)
            .filter(|message| {
                let seen = logged.iter().position(|(seq, text)| {
                    message.after.is_some_and(|after| *seq > after) && text.trim() == message.text.trim()
                });
                seen.map(|ix| logged.remove(ix)).is_none()
            })
            .map(|message| (message.text.as_str(), message.place))
            .collect()
    }

    /// Those of [`Self::unseen`] that show at `place`.
    pub fn unseen_at(&self, session: &str, blocks: &[Block], place: Place) -> Vec<&str> {
        self.unseen(session, blocks)
            .into_iter()
            .filter(|(_, at)| *at == place)
            .map(|(text, _)| text)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q: Place = Place::Queue;

    fn sent(outgoing: &mut Outgoing, id: &str, text: &str, after: Option<i64>, place: Place) {
        outgoing.push(Message {
            id: id.into(),
            session: "s1".into(),
            machine: "cm_1".into(),
            text: text.into(),
            after,
            place,
            delivery: Delivery::Sending,
        });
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
        sent(&mut outgoing, "m_1", "continue", last_logged(true, &blocks), Q);
        sent(&mut outgoing, "m_2", "continue", last_logged(true, &blocks), Q);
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
        sent(&mut outgoing, "m_1", "continue", last_logged(false, &[]), Q);
        assert_eq!(outgoing.unseen("s1", &[user(4, "continue")]), [("continue", Q)]);
    }

    /// The first message to an idle session starts its turn, so it shows in the transcript. One sent during a turn, or
    /// behind another message on its way, waits on the composer.
    #[test]
    fn only_a_message_that_starts_the_turn_shows_in_the_transcript() {
        let mut outgoing = Outgoing::default();
        assert_eq!(outgoing.place_for("s1", false), Place::Transcript);
        assert_eq!(outgoing.place_for("s1", true), Q, "a turn runs");
        sent(&mut outgoing, "m_1", "first", None, Place::Transcript);
        assert_eq!(outgoing.place_for("s1", false), Q, "another is ahead of it");
        assert_eq!(
            outgoing.place_for("s2", false),
            Place::Transcript,
            "each session on its own"
        );
        sent(&mut outgoing, "m_2", "second", None, Q);
        assert_eq!(outgoing.unseen_at("s1", &[], Place::Transcript), ["first"]);
        assert_eq!(outgoing.unseen_at("s1", &[], Q), ["second"]);
        // Its place stays once sent: the first taken, the second still waits on the composer.
        outgoing.taken("m_1");
        assert!(outgoing.unseen_at("s1", &[], Place::Transcript).is_empty());
        assert_eq!(outgoing.unseen_at("s1", &[], Q), ["second"]);
    }
}
