//! Messages to a cloud session held on this computer behind one on its way (`outgoing.rs`). Each is a waiting message
//! (`cloud/waiting.rs`) the person can rewrite, take back or send now. The next goes once nothing is on its way
//! ([`HeldBack::next`]). A message whose files go in pieces is not held: it goes at once.
//!
//! They have not been sent, so the cloud sessions' model does not hold them: they are still the person's to change.

use std::collections::HashMap;

use crate::cloud::waiting::{self, Push, Waiting};

/// The messages held here, by session.
#[derive(Default)]
pub struct HeldBack {
    by_session: HashMap<String, Waiting>,
}

impl HeldBack {
    /// Whether messages to `session` wait here already.
    pub fn holds(&self, session: &str) -> bool {
        self.by_session
            .get(session)
            .is_some_and(|held| !held.messages().is_empty())
    }

    /// The messages to `session` held here.
    pub fn held(&self, session: &str) -> Option<&Waiting> {
        self.by_session.get(session)
    }

    /// Keep `message` to `session` here, behind the others. A full queue gives it back.
    pub fn hold_back(&mut self, session: &str, message: waiting::Message) -> Push {
        self.by_session.entry(session.to_string()).or_default().push(message)
    }

    /// The next held message to send to `session`, taken off its queue. None while one is `on_its_way`, while the next
    /// is being rewritten, or when none waits.
    pub fn next(&mut self, session: &str, on_its_way: bool) -> Option<waiting::Message> {
        if on_its_way {
            return None;
        }
        let held = self.by_session.get(session)?;
        if held.holds() {
            return None;
        }
        // An empty queue is dropped before `next` would close it: the next message behind one on its way opens another.
        if held.messages().is_empty() {
            self.by_session.remove(session);
            return None;
        }
        let next = held.next();
        // It goes now, as any message: it no longer waits here.
        held.answered();
        next
    }

    /// `session` is gone: nothing waits for it here.
    pub fn forget(&mut self, session: &str) {
        if let Some(held) = self.by_session.remove(session) {
            held.end();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(text: &str) -> waiting::Message {
        waiting::Message {
            text: text.into(),
            ..waiting::Message::default()
        }
    }

    /// Messages held here go one at a time, in order, once nothing is on its way. One being rewritten holds those
    /// after it.
    #[test]
    fn held_messages_go_in_order_once_nothing_is_on_its_way() {
        let mut held_back = HeldBack::default();
        assert!(!held_back.holds("s1"));
        for text in ["second", "third"] {
            assert!(matches!(held_back.hold_back("s1", held(text)), Push::Queued));
        }
        assert!(held_back.holds("s1"));
        assert!(held_back.next("s1", true).is_none(), "first is on its way");
        let ids: Vec<u64> = held_back
            .held("s1")
            .expect("held")
            .texts()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let (hold, _) = waiting::Hold::new(held_back.held("s1").cloned().expect("held"), ids[0]).expect("second waits");
        assert!(held_back.next("s1", false).is_none(), "second is being rewritten");
        assert!(hold.save("second, rewritten".into(), Default::default()));
        let next = held_back.next("s1", false).expect("second goes");
        assert_eq!(next.text, "second, rewritten");
        assert!(held_back.next("s1", true).is_none(), "second is on its way");
        assert_eq!(
            held_back.next("s1", false).map(|message| message.text).as_deref(),
            Some("third")
        );
        assert!(held_back.next("s1", false).is_none());
        assert!(held_back.held("s1").is_none(), "an empty queue is dropped");
        // A queue dropped empty opens again for the next message behind one on its way.
        assert!(matches!(held_back.hold_back("s1", held("fifth")), Push::Queued));
        held_back.forget("s1");
        assert!(held_back.held("s1").is_none());
    }
}
