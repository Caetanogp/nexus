//! The outbox: messages sent to a Code session, here or on another machine, that the session has not answered yet.
//! Most draw in the transcript until the log shows them (the app's `pending_sends.rs`). A send to a machine that is
//! asleep, starting or reconnecting waits for it (up to the wake's deadline), and the composer is already empty:
//! without the outbox the message would show nowhere meanwhile. Each one shows, in order, until the session takes it
//! (`CodeEvent::Sent`) or refuses it (`CodeEvent::Unsent`: in its open session it stays at the transcript's end with
//! "Not sent", Try again and Edit, [`Refused`]; elsewhere it goes back to the session's draft).
//!
//! Each message has the id its sends carry ([`crate::send_once::new_id`]), and the answer names it. So an answer ends
//! its own message, whatever else went to the session meanwhile: a Continue button's send, or another window's.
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
//! Messages sent behind one on its way stay on this computer ([`Outgoing::hold_back`]), each as a waiting message
//! (`cloud/waiting.rs`) the person can rewrite, take back or send now, until nothing is on its way: then the next goes
//! ([`Outgoing::next_held`]). A message whose files go in pieces is not held: it goes at once, as before.

use std::collections::HashMap;

use nexus_workbench::send_step::Step;

use crate::attachments::Draft;
use crate::cloud::waiting::{self, Push, Waiting};
use crate::code::Block;

/// The messages on their way, by session, oldest first.
#[derive(Default)]
pub struct Outgoing {
    by_session: HashMap<String, Vec<Message>>,
    /// What the message going out to each session waits on, as the workbench last told it (`wb:send_step`).
    steps: HashMap<String, Step>,
    /// The messages behind those on their way, by session: still on this computer.
    held: HashMap<String, Waiting>,
    /// The messages the machine refused, by session, oldest first: each stays at the transcript's end with "Not sent",
    /// Try again and Edit, until one of those takes it ([`Outgoing::take_refused`]).
    refused: HashMap<String, Vec<Refused>>,
}

/// A message the session's machine refused (`CodeEvent::Unsent`), with all it held and why.
pub struct Refused {
    pub text: String,
    pub attachments: Draft,
    pub error: String,
}

struct Message {
    id: String,
    text: String,
    /// The log's last message when this one went out. None: the log had not loaded, so nothing in it can be told
    /// from an older message with the same words.
    after: Option<i64>,
    place: Place,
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
    /// Where a message to `session` sent now shows: in the transcript when no turn runs (`running`) and no other
    /// message is on its way, else on the queue.
    pub fn place_for(&self, session: &str, running: bool) -> Place {
        if running || self.waiting(session).next().is_some() {
            Place::Queue
        } else {
            Place::Transcript
        }
    }

    /// Message `id` went out to `session`, whose log ended at message `after` ([`last_logged`]). It shows at `place`
    /// until the log has it.
    pub fn sent(&mut self, session: &str, id: String, text: String, after: Option<i64>, place: Place) {
        self.by_session
            .entry(session.to_string())
            .or_default()
            .push(Message { id, text, after, place });
    }

    /// The machine answered message `id` to `session`: it took it, or refused it. An answer to a message that never
    /// waited here leaves the messages waiting. Either way the send that was going out is over, so its step goes:
    /// sends to one session go out in order, and the next one has not waited on anything yet.
    pub fn answered(&mut self, session: &str, id: &str) {
        self.steps.remove(session);
        if let Some(waiting) = self.by_session.get_mut(session) {
            waiting.retain(|message| message.id != id);
            if waiting.is_empty() {
                self.by_session.remove(session);
            }
        }
    }

    /// Whether message `id` to `session` is on its way: sent, and not answered yet.
    pub fn on_its_way(&self, session: &str, id: &str) -> bool {
        self.by_session
            .get(session)
            .is_some_and(|waiting| waiting.iter().any(|message| message.id == id))
    }

    /// `session` is gone: nothing is on its way to it, and nothing waits for it here.
    pub fn forget(&mut self, session: &str) {
        self.by_session.remove(session);
        self.refused.remove(session);
        self.steps.remove(session);
        if let Some(held) = self.held.remove(session) {
            held.end();
        }
    }

    /// The message going out to `session` waits on `step`. Sends go out in order, so the step is the oldest's. A step
    /// for a session with nothing on its way here (another window's send) is dropped.
    pub fn step(&mut self, session: &str, step: Step) {
        if self.by_session.contains_key(session) {
            self.steps.insert(session.to_string(), step);
        }
    }

    /// What the message going out to `session` waits on, if the workbench said.
    pub fn step_of(&self, session: &str) -> Option<&Step> {
        self.steps.get(session)
    }

    /// Whether a message sent to `session` now stays here ([`Self::hold_back`]): one is on its way, or others wait
    /// here already.
    pub fn holds_back(&self, session: &str) -> bool {
        self.waiting(session).next().is_some() || self.held.get(session).is_some_and(|held| !held.messages().is_empty())
    }

    /// The machine refused `message` to `session`: it stays in the transcript until sent again or edited.
    pub fn refuse(&mut self, session: &str, message: Refused) {
        self.refused.entry(session.to_string()).or_default().push(message);
    }

    /// The messages to `session` its machine refused, oldest first.
    pub fn refused(&self, session: &str) -> &[Refused] {
        self.refused.get(session).map(Vec::as_slice).unwrap_or_default()
    }

    /// Takes refused message `ix` of `session` back, for Try again or Edit.
    pub fn take_refused(&mut self, session: &str, ix: usize) -> Option<Refused> {
        let refused = self.refused.get_mut(session)?;
        let message = (ix < refused.len()).then(|| refused.remove(ix));
        if refused.is_empty() {
            self.refused.remove(session);
        }
        message
    }

    /// The messages to `session` held on this computer behind those on their way.
    pub fn held(&self, session: &str) -> Option<&Waiting> {
        self.held.get(session)
    }

    /// Keep `message` to `session` here, behind the others: it goes once nothing is on its way ([`Self::next_held`]).
    /// A full queue gives it back.
    pub fn hold_back(&mut self, session: &str, message: waiting::Message) -> Push {
        self.held.entry(session.to_string()).or_default().push(message)
    }

    /// The next held message to send to `session`, taken off its queue, once nothing is on its way. None while one is,
    /// while the next is being rewritten, or when none waits.
    pub fn next_held(&mut self, session: &str) -> Option<waiting::Message> {
        if self.waiting(session).next().is_some() {
            return None;
        }
        let held = self.held.get(session)?;
        if held.holds() {
            return None;
        }
        // An empty queue is dropped before `next` would close it: the next message behind one on its way opens another.
        if held.messages().is_empty() {
            self.held.remove(session);
            return None;
        }
        let next = held.next();
        // It goes now, as any message: it no longer waits here.
        held.answered();
        next
    }

    /// The messages still on their way to `session`, oldest first.
    pub fn waiting(&self, session: &str) -> impl Iterator<Item = &str> {
        self.by_session
            .get(session)
            .into_iter()
            .flat_map(|waiting| waiting.iter().map(|message| message.text.as_str()))
    }

    /// Those of [`Self::waiting`] that `session`'s log does not show yet, each with where it shows. Each logged message
    /// stands for one sent.
    pub fn unseen(&self, session: &str, blocks: &[Block]) -> Vec<(&str, Place)> {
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

    #[test]
    fn an_answer_ends_only_the_message_it_names() {
        let mut outgoing = Outgoing::default();
        outgoing.sent("s1", "m_1".into(), "first".into(), None, Q);
        outgoing.sent("s1", "m_2".into(), "second".into(), None, Q);
        outgoing.sent("s2", "m_3".into(), "elsewhere".into(), None, Q);
        // A Continue button's send was never in the outbox: its answer leaves the person's messages waiting. Before,
        // the oldest message went on any answer for the session.
        outgoing.answered("s1", "m_continue");
        assert_eq!(outgoing.waiting("s1").collect::<Vec<_>>(), ["first", "second"]);
        outgoing.answered("s1", "m_2");
        assert_eq!(outgoing.waiting("s1").collect::<Vec<_>>(), ["first"]);
        outgoing.answered("s1", "m_1");
        assert_eq!(outgoing.waiting("s1").count(), 0);
        assert_eq!(outgoing.waiting("s2").collect::<Vec<_>>(), ["elsewhere"]);
    }

    /// A refused message stays, by session and in order, until Try again or Edit takes it, or the session goes.
    #[test]
    fn a_refused_message_stays_until_taken() {
        let mut outgoing = Outgoing::default();
        outgoing.sent("s1", "m_1".into(), "first".into(), None, Q);
        assert!(outgoing.on_its_way("s1", "m_1"));
        assert!(!outgoing.on_its_way("s1", "m_continue"), "never waited here");
        outgoing.answered("s1", "m_1");
        assert!(!outgoing.on_its_way("s1", "m_1"));
        for text in ["first", "second"] {
            let refused = Refused {
                text: text.into(),
                attachments: Draft::default(),
                error: "No session s1.".into(),
            };
            outgoing.refuse("s1", refused);
        }
        let texts = |outgoing: &Outgoing| -> Vec<String> {
            outgoing
                .refused("s1")
                .iter()
                .map(|message| message.text.clone())
                .collect()
        };
        assert_eq!(texts(&outgoing), ["first", "second"]);
        assert!(outgoing.refused("s2").is_empty(), "each session on its own");
        assert!(outgoing.take_refused("s1", 2).is_none());
        assert_eq!(
            outgoing.take_refused("s1", 1).map(|message| message.text).as_deref(),
            Some("second")
        );
        assert_eq!(texts(&outgoing), ["first"]);
        outgoing.forget("s1");
        assert!(outgoing.refused("s1").is_empty());
    }

    #[test]
    fn a_step_lasts_until_its_message_is_answered() {
        let mut outgoing = Outgoing::default();
        outgoing.step("s1", Step::Stopping);
        assert_eq!(outgoing.step_of("s1"), None, "nothing of this window's is on its way");
        outgoing.sent("s1", "m_1".into(), "first".into(), None, Place::Transcript);
        outgoing.sent("s1", "m_2".into(), "second".into(), None, Q);
        outgoing.step("s1", Step::Stopping);
        assert_eq!(outgoing.step_of("s1"), Some(&Step::Stopping));
        outgoing.answered("s1", "m_1");
        assert_eq!(
            outgoing.step_of("s1"),
            None,
            "the next message has not waited on anything yet"
        );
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
        outgoing.sent("s1", "m_1".into(), "continue".into(), last_logged(true, &blocks), Q);
        outgoing.sent("s1", "m_2".into(), "continue".into(), last_logged(true, &blocks), Q);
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
        outgoing.sent("s1", "m_1".into(), "continue".into(), last_logged(false, &[]), Q);
        assert_eq!(outgoing.unseen("s1", &[user(4, "continue")]), [("continue", Q)]);
    }

    /// The first message to an idle session starts its turn, so it shows in the transcript. One sent during a turn, or
    /// behind another message on its way, waits on the composer.
    #[test]
    fn only_a_message_that_starts_the_turn_shows_in_the_transcript() {
        let mut outgoing = Outgoing::default();
        assert_eq!(outgoing.place_for("s1", false), Place::Transcript);
        assert_eq!(outgoing.place_for("s1", true), Q, "a turn runs");
        outgoing.sent("s1", "m_1".into(), "first".into(), None, Place::Transcript);
        assert_eq!(outgoing.place_for("s1", false), Q, "another is ahead of it");
        assert_eq!(
            outgoing.place_for("s2", false),
            Place::Transcript,
            "each session on its own"
        );
        outgoing.sent("s1", "m_2".into(), "second".into(), None, Q);
        assert_eq!(outgoing.unseen_at("s1", &[], Place::Transcript), ["first"]);
        assert_eq!(outgoing.unseen_at("s1", &[], Q), ["second"]);
        // Its place stays once sent: the first answered, the second still waits on the composer.
        outgoing.answered("s1", "m_1");
        assert!(outgoing.unseen_at("s1", &[], Place::Transcript).is_empty());
        assert_eq!(outgoing.unseen_at("s1", &[], Q), ["second"]);
    }

    fn held(text: &str) -> waiting::Message {
        waiting::Message {
            text: text.into(),
            ..waiting::Message::default()
        }
    }

    /// Messages behind one on its way stay here, in order, and go one at a time once nothing is on its way. One being
    /// rewritten holds those after it.
    #[test]
    fn messages_behind_one_on_its_way_wait_here_and_go_in_order() {
        let mut outgoing = Outgoing::default();
        assert!(!outgoing.holds_back("s1"));
        outgoing.sent("s1", "m_1".into(), "first".into(), None, Place::Transcript);
        assert!(outgoing.holds_back("s1"));
        for text in ["second", "third"] {
            assert!(matches!(outgoing.hold_back("s1", held(text)), Push::Queued));
        }
        assert!(outgoing.next_held("s1").is_none(), "first is on its way");
        outgoing.answered("s1", "m_1");
        let ids: Vec<u64> = outgoing
            .held("s1")
            .expect("held")
            .texts()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let (hold, _) = waiting::Hold::new(outgoing.held("s1").cloned().expect("held"), ids[0]).expect("second waits");
        assert!(outgoing.next_held("s1").is_none(), "second is being rewritten");
        assert!(outgoing.holds_back("s1"), "a new message goes behind it");
        assert!(hold.save("second, rewritten".into(), Default::default()));
        let next = outgoing.next_held("s1").expect("second goes");
        assert_eq!(next.text, "second, rewritten");
        outgoing.sent("s1", next.send_id.clone(), next.text, None, Q);
        assert!(outgoing.next_held("s1").is_none(), "second is on its way");
        outgoing.answered("s1", &next.send_id);
        assert_eq!(
            outgoing.next_held("s1").map(|message| message.text).as_deref(),
            Some("third")
        );
        assert!(outgoing.next_held("s1").is_none());
        assert!(outgoing.held("s1").is_none(), "an empty queue is dropped");
        // A queue dropped empty opens again for the next message behind one on its way.
        outgoing.sent("s1", "m_4".into(), "fourth".into(), None, Place::Transcript);
        assert!(matches!(outgoing.hold_back("s1", held("fifth")), Push::Queued));
        outgoing.forget("s1");
        assert!(outgoing.held("s1").is_none());
    }
}
