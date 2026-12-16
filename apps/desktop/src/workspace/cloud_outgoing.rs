//! Keep a pending row between clearing the composer and acceptance by the local runner or remote host.
//! The outbox delivers sends in order per session. Sent and Unsent each retire one row.

use std::collections::{HashMap, VecDeque};

impl super::Workspace {
    /// Register every send before dispatch so one reply cannot consume a later message's row.
    pub(super) fn send_to_session(
        &mut self,
        runs: super::runs::Runs,
        id: String,
        text: String,
        draft: crate::attachments::Draft,
        queued: bool,
    ) {
        self.cloud_ui.outgoing.sent(&id, text.clone());
        runs.send(id, text, draft, queued);
    }
}

/// The messages on their way, by session, oldest first.
#[derive(Default)]
pub(super) struct Outgoing {
    by_session: HashMap<String, VecDeque<String>>,
}

impl Outgoing {
    /// A message went out to `session`.
    pub(super) fn sent(&mut self, session: &str, text: String) {
        self.by_session.entry(session.to_string()).or_default().push_back(text);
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

    /// The messages still on their way to `session`, oldest first.
    pub(super) fn waiting(&self, session: &str) -> impl Iterator<Item = &str> {
        self.by_session
            .get(session)
            .into_iter()
            .flat_map(|waiting| waiting.iter().map(String::as_str))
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
        outgoing.sent("s1", "first".into());
        outgoing.sent("s1", "second".into());
        outgoing.sent("s2", "elsewhere".into());
        assert_eq!(outgoing.waiting("s1").collect::<Vec<_>>(), ["first", "second"]);
        outgoing.answered("s1");
        assert_eq!(outgoing.waiting("s1").collect::<Vec<_>>(), ["second"]);
        outgoing.answered("s1");
        assert_eq!(outgoing.waiting("s1").count(), 0);
        // An answer for a session with nothing waiting changes nothing.
        outgoing.answered("s1");
        assert_eq!(outgoing.waiting("s2").collect::<Vec<_>>(), ["elsewhere"]);
    }
}
