//! The messages a person sends to a new cloud session while it starts. They wait here in order, and
//! [`super::project_start::start`] sends them once the session is made, each once, each answered before the next.
//! Ending the session drops them. At most [`MAX_WAITING`] wait: each holds its attachments in memory.
//!
//! The app also keeps one per cloud session whose machine is waking, for the messages sent behind the one on its way
//! (`cloud_outgoing.rs`): they stay on this computer until it is answered.
//!
//! One message can be held while the person rewrites it in the composer ([`Hold`]): nothing from it on goes out until
//! the rewrite is saved or dropped, so the old words never leave mid-edit and the order stays.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use crate::attachments::Draft;

/// How many messages may wait for one start.
pub const MAX_WAITING: usize = 20;

/// A message typed while the session starts: its text and what the composer held besides.
#[derive(Debug, Clone, Default)]
pub struct Message {
    /// Names it while it waits ([`Waiting::push`] sets it): a position moves when the front goes out to send.
    pub id: u64,
    /// Names it to the host ([`crate::send_once`]): each send of it carries this id, so it reaches the agent once.
    /// [`Waiting::push`] sets it.
    pub send_id: String,
    pub text: String,
    pub attachments: Draft,
    /// It waits for the running turn to end (`wb_send`'s `queued`). Send now clears it ([`Waiting::send_now`]).
    pub queued: bool,
}

/// The queue of one start, shared by the session's view and the start itself. Cloned, it is the same queue.
#[derive(Clone, Default)]
pub struct Waiting(Arc<Mutex<Queue>>);

#[derive(Default)]
struct Queue {
    messages: VecDeque<Message>,
    state: State,
    last_id: u64,
    /// The message that went out and was not answered yet: a quit now can't tell whether the machine has it.
    out: Option<Message>,
    /// The message that was out when Nexus closed ([`Waiting::restored`]): the start looks for it on the machine first.
    unsure: Option<u64>,
    /// The message being rewritten in the composer ([`Hold`]): it and those after it wait.
    held: Option<u64>,
}

impl Queue {
    /// The front is the message being rewritten: nothing goes out until the rewrite ends.
    fn front_held(&self) -> bool {
        self.held.is_some() && self.messages.front().map(|message| message.id) == self.held
    }
}

/// A queue as a saved start keeps it ([`Waiting::saved`]).
#[derive(Debug, Clone, Default)]
pub struct Saved {
    /// In order, the one that was out first.
    pub messages: Vec<Message>,
    /// The first one was out: the machine may have it.
    pub out: bool,
}

/// What [`Waiting::push`] did with a message.
#[derive(Debug)]
pub enum Push {
    /// It waits, or the session was ended and it is dropped.
    Queued,
    /// Every message already went: it comes back, to be sent as any message is.
    Late(Message),
    /// [`MAX_WAITING`] messages wait already: it comes back, and the person is told.
    Full(Message),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum State {
    /// The session is not made yet: messages wait.
    #[default]
    Open,
    /// Every message went: a new one is sent as any message is.
    Sent,
    /// The session was ended: nothing waits, and nothing more is sent.
    Ended,
}

impl Waiting {
    fn with<T>(&self, change: impl FnOnce(&mut Queue) -> T) -> T {
        change(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Queue `message` behind the others. Once they all went, it comes back to be sent as any message is. After the
    /// end it is dropped. A full queue gives it back.
    pub fn push(&self, mut message: Message) -> Push {
        self.with(|queue| match queue.state {
            State::Open if queue.messages.len() >= MAX_WAITING => Push::Full(message),
            State::Open => {
                queue.last_id += 1;
                message.id = queue.last_id;
                message.send_id = crate::send_once::new_id();
                queue.messages.push_back(message);
                Push::Queued
            }
            State::Sent => Push::Late(message),
            State::Ended => Push::Queued,
        })
    }

    /// Whether no more messages can wait.
    pub fn is_full(&self) -> bool {
        self.with(|queue| queue.state == State::Open && queue.messages.len() >= MAX_WAITING)
    }

    /// The next message to send, taken off the queue. None once none is left: the queue is then done, and a later
    /// [`Waiting::push`] comes back to its caller. None too while the front is being rewritten ([`Waiting::holds`]),
    /// but the queue stays open.
    pub fn next(&self) -> Option<Message> {
        self.with(|queue| {
            if queue.state != State::Open || queue.front_held() {
                return None;
            }
            let next = queue.messages.pop_front();
            if next.is_none() {
                queue.state = State::Sent;
            }
            queue.out = next.clone();
            next
        })
    }

    /// The message that went out was answered, or its answer was lost: it does not wait here any more.
    pub fn answered(&self) {
        self.with(|queue| queue.out = None);
    }

    /// Closes the queue when nothing waits: true when a later message is sent as any message is.
    pub fn close_empty(&self) -> bool {
        self.with(|queue| {
            if queue.state == State::Open && queue.messages.is_empty() {
                queue.state = State::Sent;
            }
            queue.state == State::Sent
        })
    }

    /// Send now on waiting message `id`: it goes first, and joins the running turn.
    pub fn send_now(&self, id: u64) {
        self.with(|queue| {
            if let Some(at) = queue.messages.iter().position(|message| message.id == id)
                && let Some(mut message) = queue.messages.remove(at)
            {
                message.queued = false;
                queue.messages.push_front(message);
            }
        });
    }

    /// What waits, for a start kept across a restart.
    pub fn saved(&self) -> Saved {
        self.with(|queue| Saved {
            messages: queue.out.iter().chain(&queue.messages).cloned().collect(),
            out: queue.out.is_some(),
        })
    }

    /// The queue a start had when Nexus closed.
    pub fn restored(saved: Saved) -> Waiting {
        let unsure = saved.messages.first().filter(|_| saved.out).map(|message| message.id);
        Waiting(Arc::new(Mutex::new(Queue {
            last_id: saved.messages.iter().map(|message| message.id).max().unwrap_or(0),
            messages: saved.messages.into(),
            unsure,
            ..Queue::default()
        })))
    }

    /// The message that was out when Nexus closed, while it still waits. Read once.
    pub(super) fn take_unsure(&self) -> Option<Message> {
        self.with(|queue| {
            let id = queue.unsure.take()?;
            queue.messages.iter().find(|message| message.id == id).cloned()
        })
    }

    /// A message whose send failed goes back first, for the next try.
    pub fn put_back(&self, message: Message) {
        self.with(|queue| {
            queue.out = None;
            if queue.state != State::Ended {
                queue.state = State::Open;
                queue.messages.push_front(message);
            }
        });
    }

    /// Takes waiting message `id` back off the queue. None when it went out meanwhile.
    pub fn take_back(&self, id: u64) -> Option<Message> {
        self.with(|queue| {
            let at = queue.messages.iter().position(|message| message.id == id)?;
            if queue.held == Some(id) {
                queue.held = None;
            }
            queue.messages.remove(at)
        })
    }

    /// Everything still waiting, taken off the queue (Edit puts it back in the composer).
    pub fn take_all(&self) -> Vec<Message> {
        self.with(|queue| {
            queue.held = None;
            queue.messages.drain(..).collect()
        })
    }

    /// Whether waiting message `id` is still here.
    pub fn contains(&self, id: u64) -> bool {
        self.with(|queue| queue.messages.iter().any(|message| message.id == id))
    }

    /// Whether the next message to go is being rewritten: the sender waits for the rewrite to end.
    pub fn holds(&self) -> bool {
        self.with(|queue| queue.state == State::Open && queue.front_held())
    }

    /// The message being rewritten, if any.
    pub fn held(&self) -> Option<u64> {
        self.with(|queue| queue.held)
    }

    /// Holds message `id` for a rewrite: it and the messages after it stay here until [`Waiting::release`] or
    /// [`Waiting::replace`]. None when it went out meanwhile.
    fn hold(&self, id: u64) -> Option<Message> {
        self.with(|queue| {
            let message = queue.messages.iter().find(|message| message.id == id)?.clone();
            queue.held = Some(id);
            Some(message)
        })
    }

    /// The rewrite ended with no change: the queue goes on.
    fn release(&self, id: u64) {
        self.with(|queue| {
            if queue.held == Some(id) {
                queue.held = None;
            }
        });
    }

    /// The rewrite was saved: message `id` takes the new words and attachments, keeps its place, and the queue goes
    /// on. False when it is no longer here.
    fn replace(&self, id: u64, text: String, attachments: Draft) -> bool {
        self.with(|queue| {
            if queue.held == Some(id) {
                queue.held = None;
            }
            let Some(message) = queue.messages.iter_mut().find(|message| message.id == id) else {
                return false;
            };
            message.text = text;
            message.attachments = attachments;
            true
        })
    }

    /// Gateway ended the session and another one may start: a message typed from now on waits for it, as the first
    /// session's did ([`super::project_start::ProjectRun::next_session`]).
    pub fn reopen(&self) {
        self.with(|queue| {
            if queue.state == State::Sent {
                queue.state = State::Open;
            }
        });
    }

    /// The session was ended: what waits is dropped, and nothing more is sent.
    pub fn end(&self) {
        self.with(|queue| {
            queue.messages.clear();
            queue.held = None;
            queue.out = None;
            queue.state = State::Ended;
        });
    }

    pub fn ended(&self) -> bool {
        self.with(|queue| queue.state == State::Ended)
    }

    /// Whether messages still wait for the session to be made.
    pub fn is_open(&self) -> bool {
        self.with(|queue| queue.state == State::Open)
    }

    /// The waiting messages, in order.
    pub fn messages(&self) -> Vec<Message> {
        self.with(|queue| queue.messages.iter().cloned().collect())
    }

    /// The waiting messages' ids and texts, in order.
    pub fn texts(&self) -> Vec<(u64, String)> {
        self.with(|queue| {
            queue
                .messages
                .iter()
                .map(|message| (message.id, message.text.clone()))
                .collect()
        })
    }
}

/// A waiting message held while the person rewrites it in the composer. It and the messages after it stay on this
/// computer while this lives. Save gives it the new words in its place; dropping it (Cancel, leaving the session,
/// closing the window) lets the queue go on as it was.
pub struct Hold {
    waiting: Waiting,
    id: u64,
    /// Saved: `replace` let the queue go already.
    done: bool,
}

impl Hold {
    /// Holds message `id` of `waiting`, with the message as it is now. None when it went out meanwhile.
    pub fn new(waiting: Waiting, id: u64) -> Option<(Hold, Message)> {
        let message = waiting.hold(id)?;
        Some((
            Hold {
                waiting,
                id,
                done: false,
            },
            message,
        ))
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// The queue it holds.
    pub fn waiting(&self) -> &Waiting {
        &self.waiting
    }

    /// Whether the message is still waiting: it was not taken back, and the queue did not end.
    pub fn waits(&self) -> bool {
        self.waiting.contains(self.id)
    }

    /// Save the rewrite: the message keeps its place with the new words and attachments, and the queue goes on.
    pub fn save(mut self, text: String, attachments: Draft) -> bool {
        self.done = true;
        self.waiting.replace(self.id, text, attachments)
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        if !self.done {
            self.waiting.release(self.id);
        }
    }
}

impl fmt::Debug for Waiting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (count, state) = self.with(|queue| (queue.messages.len(), queue.state));
        f.debug_struct("Waiting")
            .field("messages", &count)
            .field("state", &state)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(text: &str) -> Message {
        Message {
            text: text.into(),
            ..Message::default()
        }
    }

    fn drain(waiting: &Waiting) -> Vec<String> {
        std::iter::from_fn(|| waiting.next())
            .map(|message| message.text)
            .collect()
    }

    #[test]
    fn messages_go_in_the_order_they_were_sent() {
        let waiting = Waiting::default();
        for text in ["one", "two", "three"] {
            assert!(matches!(waiting.push(message(text)), Push::Queued));
        }
        let texts: Vec<String> = waiting.texts().into_iter().map(|(_, text)| text).collect();
        assert_eq!(texts, ["one", "two", "three"]);
        assert_eq!(drain(&waiting), ["one", "two", "three"]);
    }

    #[test]
    fn each_message_goes_once() {
        let waiting = Waiting::default();
        let shared = waiting.clone();
        assert!(matches!(waiting.push(message("one")), Push::Queued));
        assert_eq!(drain(&shared), ["one"]);
        // Done: a second drain (a retry) sends nothing again.
        assert!(drain(&shared).is_empty());
        assert!(!waiting.is_open());
        // A message after that comes back, to be sent as any message is.
        let Push::Late(late) = waiting.push(message("late")) else {
            panic!("sent as any message")
        };
        assert_eq!(late.text, "late");
        assert!(drain(&shared).is_empty());
    }

    #[test]
    fn a_failed_send_goes_first_on_the_next_try() {
        let waiting = Waiting::default();
        for text in ["one", "two"] {
            assert!(matches!(waiting.push(message(text)), Push::Queued));
        }
        let first = waiting.next().expect("one");
        waiting.put_back(first);
        assert!(matches!(waiting.push(message("three")), Push::Queued));
        assert_eq!(drain(&waiting), ["one", "two", "three"]);
    }

    #[test]
    fn ending_the_session_drops_what_waits() {
        let waiting = Waiting::default();
        let shared = waiting.clone();
        assert!(matches!(waiting.push(message("one")), Push::Queued));
        waiting.end();
        assert!(shared.ended());
        assert!(waiting.texts().is_empty());
        assert!(drain(&shared).is_empty());
        // Nothing queues or goes back after the end.
        assert!(matches!(waiting.push(message("two")), Push::Queued));
        waiting.put_back(message("three"));
        assert!(drain(&shared).is_empty());
    }

    #[test]
    fn a_message_taken_back_is_not_sent() {
        let waiting = Waiting::default();
        for text in ["one", "two", "three"] {
            assert!(matches!(waiting.push(message(text)), Push::Queued));
        }
        let ids: Vec<u64> = waiting.texts().into_iter().map(|(id, _)| id).collect();
        assert_eq!(
            waiting.take_back(ids[1]).map(|message| message.text).as_deref(),
            Some("two")
        );
        assert_eq!(drain(&waiting), ["one", "three"]);
    }

    /// A quit while a message is on its way keeps it, marked: the machine may have it already.
    #[test]
    fn a_restored_queue_keeps_its_order_and_the_message_that_was_out() {
        let waiting = Waiting::default();
        for text in ["one", "two"] {
            assert!(matches!(waiting.push(message(text)), Push::Queued));
        }
        let out = waiting.next().expect("one");
        let restored = Waiting::restored(waiting.saved());
        assert_eq!(restored.take_unsure().map(|message| message.id), Some(out.id));
        assert!(matches!(restored.push(message("three")), Push::Queued));
        assert_eq!(drain(&restored), ["one", "two", "three"]);

        waiting.answered();
        let restored = Waiting::restored(waiting.saved());
        assert!(restored.take_unsure().is_none());
        assert_eq!(drain(&restored), ["two"]);
    }

    #[test]
    fn send_now_goes_first_and_joins_the_turn() {
        let waiting = Waiting::default();
        for text in ["one", "two"] {
            let message = Message {
                queued: true,
                ..message(text)
            };
            assert!(matches!(waiting.push(message), Push::Queued));
        }
        waiting.send_now(waiting.texts()[1].0);
        let sent: Vec<_> = std::iter::from_fn(|| waiting.next())
            .map(|message| (message.text, message.queued))
            .collect();
        assert_eq!(sent, [("two".into(), false), ("one".into(), true)]);
    }

    /// The chip the person pressed is the one that comes back, even when the front went out to send meanwhile.
    #[test]
    fn taking_back_by_id_survives_the_front_going_out() {
        let waiting = Waiting::default();
        for text in ["one", "two", "three"] {
            assert!(matches!(waiting.push(message(text)), Push::Queued));
        }
        let ids: Vec<u64> = waiting.texts().into_iter().map(|(id, _)| id).collect();
        // The chip of "two" was drawn at position 1; `send_waiting` took "one" before the press landed.
        assert_eq!(waiting.next().map(|message| message.text).as_deref(), Some("one"));
        assert_eq!(
            waiting.take_back(ids[1]).map(|message| message.text).as_deref(),
            Some("two")
        );
        // A press on the chip of a message that went out takes nothing back.
        assert!(waiting.take_back(ids[0]).is_none());
        assert_eq!(drain(&waiting), ["three"]);
    }

    /// A message being rewritten holds the queue from it on: what is ahead of it goes, it and what follows wait. Save
    /// gives it the new words in its place; dropping the hold lets the old words go.
    #[test]
    fn a_held_message_and_those_after_it_wait_for_the_rewrite() {
        let waiting = Waiting::default();
        for text in ["one", "two", "three"] {
            assert!(matches!(waiting.push(message(text)), Push::Queued));
        }
        let ids: Vec<u64> = waiting.texts().into_iter().map(|(id, _)| id).collect();
        let (hold, held) = Hold::new(waiting.clone(), ids[1]).expect("two waits");
        assert_eq!(held.text, "two");
        assert_eq!(waiting.next().map(|message| message.text).as_deref(), Some("one"));
        assert!(waiting.next().is_none(), "two is being rewritten");
        assert!(waiting.holds());
        assert!(waiting.is_open(), "the queue is not done");
        assert!(hold.save("two, rewritten".into(), Draft::default()));
        assert!(!waiting.holds());
        assert_eq!(drain(&waiting), ["two, rewritten", "three"]);

        let waiting = Waiting::default();
        assert!(matches!(waiting.push(message("one")), Push::Queued));
        let id = waiting.texts()[0].0;
        let (hold, _) = Hold::new(waiting.clone(), id).expect("one waits");
        assert!(waiting.next().is_none());
        drop(hold);
        assert_eq!(drain(&waiting), ["one"], "a dropped hold sends the old words");
    }

    #[test]
    fn taking_back_a_held_message_lets_the_queue_go() {
        let waiting = Waiting::default();
        for text in ["one", "two"] {
            assert!(matches!(waiting.push(message(text)), Push::Queued));
        }
        let id = waiting.texts()[0].0;
        let (hold, _) = Hold::new(waiting.clone(), id).expect("one waits");
        assert!(waiting.take_back(id).is_some());
        assert!(!hold.waits(), "it is gone");
        assert_eq!(drain(&waiting), ["two"]);
        assert!(Hold::new(waiting.clone(), id).is_none(), "nothing to hold");
    }

    #[test]
    fn no_more_than_the_cap_wait() {
        let waiting = Waiting::default();
        for ix in 0..MAX_WAITING {
            assert!(matches!(waiting.push(message(&ix.to_string())), Push::Queued));
        }
        assert!(waiting.is_full());
        let Push::Full(over) = waiting.push(message("over")) else {
            panic!("full")
        };
        assert_eq!(over.text, "over");
        assert_eq!(waiting.texts().len(), MAX_WAITING);
        // One goes out: there is room again.
        assert!(waiting.next().is_some());
        assert!(!waiting.is_full());
    }
}
