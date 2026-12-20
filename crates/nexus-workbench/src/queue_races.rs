//! The person takes back or rewrites a queued message, or presses Send now on it, just as it left the queue: the queue
//! gave it to the agent, or the run ended. The row they pressed was drawn a moment before. Nothing here refuses them:
//!
//! - Take back a message the agent already has, or one the run ended with: there is nothing left to take back. Ok. One
//!   the run ended with is logged as taken back, so its row goes.
//! - Rewrite a message the agent already has: the new words go as a follow-up message, queued behind the turn.
//! - Rewrite, or Send now, a message the run ended with before the agent got it: it starts the agent, as a message
//!   sent now does.
//!
//! Only the person's own message that went through the queue gets this. Another session's message, a message already taken back
//! and a number that names no message keep their refusal (`linked_inbox` tests).

use crate::event::{Image, StoredEvent, WbEvent};
use crate::queued_delivery::{Delivery, Queue};
use crate::{LiveState, Result, Workbench};
use nexus_task::SpawnBoxed;

/// The refusal for a number that names no queued message of the person's, or one taken back.
pub(crate) const NOT_WAITING: &str = "That message is no longer waiting.";

/// Where queued message `seq` went, by the session's log, once it is no longer in the live queue.
#[derive(Debug, PartialEq)]
pub(crate) enum Left {
    /// The agent has it.
    Given,
    /// The run ended before the agent got it. Its words and images as they last stood.
    Unsent { text: String, images: Vec<Image> },
    /// Taken back already.
    Cancelled,
    /// Not a queued message of the person's.
    Unknown,
}

/// The place of the queued message `seq` in `state`, while the run goes on and the agent has not been given it.
pub(crate) fn place(state: &LiveState, seq: i64) -> Option<usize> {
    if state.done {
        return None;
    }
    state
        .turns
        .iter()
        .position(|turn| turn.seq == Some(seq) && turn.held.is_some())
}

/// Where the person's message `seq` went, from `events` (the session's whole log). `ended`: the run that queued it
/// ended, or is ending, so a message still in the log's queue never reached the agent. While the run goes on, a
/// message the live queue no longer holds was given to the agent, whatever the log shows yet.
pub(crate) fn left(events: &[StoredEvent], seq: i64, ended: bool) -> Left {
    let Some(images) = events.iter().find_map(|stored| match &stored.event {
        WbEvent::User {
            images,
            from: None,
            inbox_ids,
            ..
        } if stored.seq == seq && inbox_ids.is_empty() => Some(images.clone()),
        _ => None,
    }) else {
        return Left::Unknown;
    };
    let rows: Vec<_> = events
        .iter()
        .map(|stored| (stored.seq, stored.at, stored.event.clone()))
        .collect();
    let queue = Queue::of(&rows);
    if queue.cancelled.contains(&seq) {
        return Left::Cancelled;
    }
    let queued = queue.waiting.iter().any(|(waiting, _)| *waiting == seq);
    let dropped = queue.delivery.get(&seq) == Some(&Delivery::Dropped);
    if !queued && !dropped && !queue.delivery.contains_key(&seq) {
        // Never queued: it opened a turn of its own as it was sent, so no queue row stood for it.
        return Left::Unknown;
    }
    if !ended || !(queued || dropped) {
        return Left::Given;
    }
    // Its last rewrite, else its first words.
    let text = events
        .iter()
        .rev()
        .find_map(|stored| match &stored.event {
            WbEvent::QueueEdit { seq: edited, text } if *edited == seq => Some(text.clone()),
            WbEvent::User { text, .. } if stored.seq == seq => Some(text.clone()),
            _ => None,
        })
        .unwrap_or_default();
    Left::Unsent { text, images }
}

/// What to send in place of a queued message that left the queue: `queued` waits for the turn under way.
pub(crate) struct Resend {
    pub(crate) text: String,
    pub(crate) images: Vec<Image>,
    pub(crate) queued: bool,
    /// The Desktop's direct-input authority the person's action carried (`app_actions::setup_rights`).
    pub(crate) authority: Option<crate::app_actions::setup_rights::Authority>,
}

impl Workbench {
    /// Where the person's message `seq` went, by the session's log.
    pub(crate) fn left_queue(&self, thread_id: &str, seq: i64, ended: bool) -> Result<Left> {
        let events = self.reader().events_after(thread_id, 0)?;
        Ok(left(&events, seq, ended))
    }

    /// A take-back of the person's message `seq` the live queue no longer holds: Ok, as nothing is left to take back.
    /// One the run ended with is logged as taken back, so its row goes instead of waiting there unsent.
    pub(crate) fn cancel_left(&self, thread_id: &str, seq: i64, ended: bool) -> Result<()> {
        match self.left_queue(thread_id, seq, ended)? {
            Left::Given | Left::Cancelled => Ok(()),
            Left::Unsent { .. } => self.append(thread_id, WbEvent::QueueCancel { seq }).map(|_| ()),
            Left::Unknown => Err(NOT_WAITING.into()),
        }
    }

    /// A rewrite of the person's message `seq` the live queue no longer holds: `text` and the `added` images go as a
    /// follow-up queued behind the turn under way, or start the agent. A message the run never gave the agent keeps its
    /// own images too. Another session's message (one with a `lead`) keeps its refusal.
    pub(crate) fn edit_left(
        &self,
        thread_id: &str,
        seq: i64,
        (lead, text, added): (&str, &str, Vec<Image>),
        authority: Option<crate::app_actions::setup_rights::Authority>,
        ended: bool,
    ) -> Result<()> {
        if !lead.is_empty() {
            return Err(NOT_WAITING.into());
        }
        let images = match self.left_queue(thread_id, seq, ended)? {
            Left::Given => added,
            Left::Unsent { mut images, .. } => {
                images.extend(added);
                images
            }
            Left::Cancelled | Left::Unknown => return Err(NOT_WAITING.into()),
        };
        if text.trim().is_empty() && images.is_empty() {
            return Err("The message is empty. Remove it from the queue instead.".into());
        }
        self.resend(
            thread_id,
            Resend {
                text: text.into(),
                images,
                queued: true,
                authority,
            },
        )
    }

    /// A Send now on the person's message `seq` once the run that queued it ended: a message it never gave the agent
    /// starts the agent, and one the agent had needs nothing more.
    pub(crate) fn steer_left(&self, thread_id: &str, seq: i64) -> Result<()> {
        match self.left_queue(thread_id, seq, true)? {
            Left::Given => Ok(()),
            Left::Unsent { text, images } => self.resend(
                thread_id,
                Resend {
                    text,
                    images,
                    queued: false,
                    authority: crate::app_actions::setup_rights::direct_input(),
                },
            ),
            Left::Cancelled | Left::Unknown => Err(NOT_WAITING.into()),
        }
    }

    /// Sends `resend` as the person's own message, from a task: the caller holds no lock and answers at once. It goes
    /// as any message the person sends does: into the turn under way, behind it (`queued`), or as a new run.
    pub(crate) fn resend(&self, thread_id: &str, resend: Resend) -> Result<()> {
        // A caller outside the runtime (a plain test) has nothing to send from: it hears the old refusal.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return Err(NOT_WAITING.into());
        };
        let (this, thread_id) = (self.clone(), thread_id.to_string());
        runtime.spawn_boxed(async move {
            let Resend {
                text,
                images,
                queued,
                authority,
            } = resend;
            let sent = crate::app_actions::setup_rights::with_input(
                authority,
                this.send_message_as(&thread_id, &text, images, "", queued),
            )
            .await;
            if let Err(error) = sent {
                eprintln!("nexus-workbench: {thread_id}: {error}");
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// Events numbered from 1, in order, from their JSON.
    fn log(rows: Value) -> Vec<StoredEvent> {
        let rows: Vec<Value> = serde_json::from_value(rows).expect("rows");
        rows.into_iter()
            .enumerate()
            .map(|(at, row)| StoredEvent {
                thread_id: "t".into(),
                seq: at as i64 + 1,
                at: at as i64,
                event: serde_json::from_value(row).expect("event"),
            })
            .collect()
    }

    fn user(text: &str) -> Value {
        json!({"kind": "user", "text": text})
    }

    fn start() -> Value {
        json!({"kind": "turnStart", "turnId": "turn"})
    }

    fn end() -> Value {
        json!({"kind": "turnEnd", "turnId": "turn", "status": "interrupted", "costUsd": null, "durationMs": 0, "error": null})
    }

    /// A turn under way (1, 2) and two messages queued behind it (3, 4), then `more`.
    fn busy(more: &[Value]) -> Vec<StoredEvent> {
        let mut rows = vec![user("slow"), start(), user("first"), user("second")];
        rows.extend_from_slice(more);
        log(Value::Array(rows))
    }

    fn unsent(text: &str) -> Left {
        Left::Unsent {
            text: text.into(),
            images: vec![],
        }
    }

    #[test]
    fn a_message_the_live_queue_let_go_was_given() {
        assert_eq!(left(&busy(&[]), 3, false), Left::Given);
        // Handed to the next turn as the last one ended.
        assert_eq!(left(&busy(&[end(), start()]), 3, true), Left::Given);
    }

    #[test]
    fn a_queued_message_the_run_ended_with_is_unsent_with_its_last_words() {
        let edit = json!({"kind": "queueEdit", "seq": 4, "text": "rewritten"});
        // The run is ending: its last events are not written yet.
        assert_eq!(left(&busy(std::slice::from_ref(&edit)), 4, true), unsent("rewritten"));
        // The run ended: its turn ended and nothing started after it.
        let stopped = busy(&[edit, end(), json!({"kind": "notice", "text": "stopped"})]);
        assert_eq!(left(&stopped, 3, true), unsent("first"));
        assert_eq!(left(&stopped, 4, true), unsent("rewritten"));
    }

    #[test]
    fn a_message_taken_back_or_not_the_persons_keeps_its_refusal() {
        let cancelled = busy(&[json!({"kind": "queueCancel", "seq": 3})]);
        assert_eq!(left(&cancelled, 3, false), Left::Cancelled);
        assert_eq!(left(&cancelled, 3, true), Left::Cancelled);
        assert_eq!(
            left(&cancelled, 2, false),
            Left::Unknown,
            "a turn's start is no message"
        );
        assert_eq!(left(&cancelled, 99, true), Left::Unknown);
        // The turn under way's own message was never queued: no queue row stood for it.
        assert_eq!(left(&cancelled, 1, false), Left::Unknown);
        assert_eq!(left(&cancelled, 1, true), Left::Unknown);
        let peer =
            json!({"kind": "user", "text": "from a peer", "from": {"kind": "session", "threadId": "p", "title": "P"}});
        assert_eq!(left(&busy(&[peer]), 5, true), Left::Unknown);
    }
}
