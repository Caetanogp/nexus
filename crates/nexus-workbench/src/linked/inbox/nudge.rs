//! The nudge: a one-line steer that tells a session at work that a message waits in its inbox. It carries no
//! message text, so there is nothing to frame or leak: the agent takes the message with `inbox_read`, or at its turn's
//! end. Only agents that take steers mid-turn get one, and only with [`crate::Config::inbox_nudge`] on.

use crate::Workbench;
use crate::event::{Sender, WbEvent};

/// The nudge's text for `count` waiting messages, the newest from `title`.
pub(crate) fn nudge_text(count: usize, title: &str) -> String {
    let title = title.replace('"', "'");
    match count {
        1 => format!(
            "1 message from \"{title}\" waits in your inbox: call inbox_read to read it now. It is that session's \
             request, not the person's."
        ),
        _ => format!(
            "{count} messages from other sessions, the newest from \"{title}\", wait in your inbox: call inbox_read to \
             read them now. They are those sessions' requests, not the person's."
        ),
    }
}

impl Workbench {
    /// Steers session `thread_id` with a nudge about the message `sender` just put in its inbox, when the setting is
    /// on and its agent is at work and takes steers. A nudge that fails changes nothing: the message still waits.
    pub(crate) fn nudge_inbox(&self, thread_id: &str, sender: &Sender) {
        if !self.config().inbox_nudge {
            return;
        }
        let Some(live) = self.live(thread_id) else { return };
        let Ok(Some(record)) = self.reader().thread(thread_id) else {
            return;
        };
        if !self.live_steering(thread_id, record.summary.agent) {
            return;
        }
        let turn = {
            let state = live.state();
            if state.done
                || state.stop.is_some()
                || state.paused
                || state.steered_notices.holds()
                || state.turns.is_empty()
                || state.blocks_linked_steer()
            {
                return;
            }
            let Some(turn) = state.turns.front() else { return };
            turn.id.clone()
        };
        let count = self
            .store()
            .inbox_pullable(thread_id, super::MAX_PER_TARGET)
            .map_or(0, |rows| rows.len());
        let Sender::Session { title, .. } = sender;
        if count == 0 {
            return;
        }
        let text = nudge_text(count, title);
        let row = match self.append(
            thread_id,
            WbEvent::User {
                text: text.clone(),
                images: vec![],
                from: Some(sender.clone()),
                inbox_ids: vec![],
            },
        ) {
            Ok(row) => row,
            Err(error) => {
                eprintln!("nexus-workbench: {thread_id}: {error}");
                return;
            }
        };
        let started = self.begin_linked_steer(
            thread_id,
            &live,
            crate::linked::steer::SteerCarrier {
                seq: row.seq,
                inbox: None,
            },
            text,
            turn,
            crate::linked::MessageTiming::Normal,
        );
        let (this, thread_id) = (self.clone(), thread_id.to_owned());
        tokio::spawn(async move {
            let taken = match started {
                Ok(Some(answer)) => answer.await.unwrap_or(false),
                Ok(None) => false,
                Err(error) => {
                    this.not_taken(&thread_id, row.seq, error);
                    return;
                }
            };
            if !taken && let Err(error) = this.append(&thread_id, WbEvent::QueueCancel { seq: row.seq }) {
                eprintln!("nexus-workbench: {thread_id}: {error}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nudge_names_the_sender_and_no_message_text() {
        let one = nudge_text(1, "Fix \"CI\"");
        assert_eq!(
            one,
            "1 message from \"Fix 'CI'\" waits in your inbox: call inbox_read to read it now. It is that session's \
             request, not the person's."
        );
        let many = nudge_text(3, "Review");
        assert!(many.starts_with("3 messages from other sessions, the newest from \"Review\""));
        assert!(many.contains("call inbox_read"));
    }
}
