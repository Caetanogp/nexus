//! Mid-turn steers from a parent session to a running direct child.
//!
//! Only agents with `SessionFeatures::steers_mid_turn` accept a steer mid-turn. Every other busy target, and a steer
//! the agent did not take, gets the message in its inbox, delivered at its next idle point (`linked::inbox`).

use super::inbox::{Accepted, InboxId};
use super::messages::{MessageStatus, SentMessage};
use super::{MessageTiming, OrchCode, OrchError, refuse};
use std::time::Duration;
use tokio::sync::oneshot;

use crate::driver::Say;
use crate::event::{Sender, ThreadStatus, WbEvent};
use crate::store::ThreadRecord;
use crate::{Live, LiveState, SteerSource, Workbench};

/// Refusal text when `message_child` targets an archived child session.
pub(crate) const ARCHIVED: &str = "That session is archived and cannot take messages. Restore it first, or start a \
                                   new session.";

/// Whether a session is idle, in a live turn, or unavailable for a message.
pub(super) enum BusyState {
    /// No active turn, no pending input, not stopping, and not starting.
    Idle,
    /// Live process with an active turn or lined-up input, neither done nor stopping.
    ActiveTurn(String),
    /// A notice can still start a follow-up before the inbox is delivered.
    NoticeHeld,
    /// Starting, stopping, or exited while still registered.
    Unavailable,
}

/// How `message_child` delivers to a direct child based on its current run state.
pub(super) enum ChildDelivery {
    /// The child has no active turn or pending input. Start a normal message turn.
    Idle,
    /// The child runs an agent that takes steers mid-turn. Deliver at its next step.
    Steer(String),
    /// The child is in a turn on an agent that cannot steer mid-turn. Its inbox holds it until that turn ends.
    Queue,
    /// The child is starting, stopping, or done.
    Unavailable,
}

/// Formats a parent's steer so the child sees which session sent it and knows it is not from the person.
///
/// It follows the same "Message from ... not the person's" framing as the idle and peer paths, and avoids every
/// notice marker other readers inspect (`Workbench::steer_notice`).
pub(crate) fn steer_text(parent_title: &str, parent_id: &str, text: &str) -> String {
    format!(
        "Message from session \"{parent_title}\" ({parent_id}). It is that session's request, not the person's.\n\n{text}"
    )
}

fn admits_timing(state: &LiveState, timing: MessageTiming) -> bool {
    timing == MessageTiming::Normal || state.turns.front().is_some_and(|turn| !turn.person)
}

pub(crate) struct SteerCarrier {
    pub seq: i64,
    pub inbox: Option<InboxId>,
}

pub(crate) struct PendingSteer {
    inbox: Option<InboxId>,
    turn: String,
    timing: MessageTiming,
    answer: oneshot::Sender<bool>,
}

impl LiveState {
    pub(crate) fn linked_steer_current(&self, seq: i64) -> bool {
        self.can_send_input()
            && !self.paused
            && !self.blocks_linked_steer()
            && !self.steered_notices.holds()
            && self.linked_steers.get(&seq).is_some_and(|steer| {
                admits_timing(self, steer.timing)
                    && self
                        .turns
                        .front()
                        .is_some_and(|turn| turn.id == steer.turn && !turn.stopping)
            })
    }
}

impl Workbench {
    pub(crate) fn answer_linked_steer(&self, thread_id: &str, live: &Live, seq: i64, taken: bool) -> crate::Result<()> {
        let pending = {
            let mut state = live.state();
            let Some(pending) = state.linked_steers.remove(&seq) else {
                return Ok(());
            };
            if taken && let Some(turn) = state.turns.front_mut().filter(|turn| turn.id == pending.turn) {
                turn.watch_turn = false;
                turn.spontaneous = false;
            }
            if !taken {
                state.unread.retain(|(row, _)| *row != seq);
            } else if state.unread.iter().any(|(row, _)| *row == seq) {
                state.steering.insert(seq, SteerSource::Linked);
            }
            pending
        };
        let logged = match (taken, pending.inbox) {
            (taken, Some(id)) => self.settle_inbox_steer(thread_id, id, taken),
            (true, None) => self.append(thread_id, WbEvent::QueueSteer { seq }).map(|_| ()),
            (false, None) => Ok(()),
        };
        let _ = pending.answer.send(taken);
        logged
    }

    pub(crate) fn decline_unanswered_steers(&self, thread_id: &str, live: &Live, turn: &str) {
        let seqs: Vec<_> = live
            .state()
            .linked_steers
            .iter()
            .filter_map(|(&seq, steer)| (steer.turn == turn).then_some(seq))
            .collect();
        for seq in seqs {
            if let Err(error) = self.answer_linked_steer(thread_id, live, seq, false) {
                eprintln!("nexus-workbench: {thread_id}: {error}");
            }
        }
    }

    pub(crate) fn begin_linked_steer(
        &self,
        thread_id: &str,
        live: &Live,
        carrier: SteerCarrier,
        text: String,
        turn: String,
        timing: MessageTiming,
    ) -> crate::Result<Option<oneshot::Receiver<bool>>> {
        let SteerCarrier { seq, inbox } = carrier;
        let setup_authority = inbox.and_then(|id| {
            self.setup_provenance()
                .authority(&crate::app_actions::setup_rights::Evidence::Inbox(id.0))
        });
        let (answer, received) = oneshot::channel();
        {
            let mut state = live.state();
            state.linked_steers.insert(
                seq,
                PendingSteer {
                    turn,
                    timing,
                    answer,
                    inbox,
                },
            );
        }
        let started = self.begin_turn_if(
            thread_id,
            live,
            true,
            Some(Say::LinkedSteer {
                seq,
                text,
                setup_authority,
            }),
            Some(seq),
            false,
            |state| admits_timing(state, timing),
            crate::steered_notices::TurnCause::Ordinary,
        );
        if matches!(started, Ok(true)) {
            return Ok(Some(received));
        }
        self.answer_linked_steer(thread_id, live, seq, false)?;
        started.map(|_| None)
    }

    /// Classifies whether `thread_id` is idle, in an active live turn, or unavailable.
    pub(super) fn busy_state(&self, thread_id: &str) -> Result<BusyState, OrchError> {
        if let Some(live) = self.live(thread_id) {
            let state = live.state();
            if !state.can_send_input() || state.blocks_linked_steer() {
                return Ok(BusyState::Unavailable);
            }
            if state.steered_notices.holds() {
                return Ok(BusyState::NoticeHeld);
            }
            if let Some(turn) = state.turns.front() {
                return Ok(BusyState::ActiveTurn(turn.id.clone()));
            }
            return Ok(if state.unsent.is_empty() {
                BusyState::Idle
            } else {
                BusyState::Unavailable
            });
        }
        let starting = self
            .reader()
            .thread(thread_id)?
            .is_some_and(|record| record.summary.status == ThreadStatus::Starting);
        Ok(if starting {
            BusyState::Unavailable
        } else {
            BusyState::Idle
        })
    }

    /// Classifies how a direct child can accept a parent's message right now.
    pub(super) fn child_delivery(&self, child: &ThreadRecord) -> Result<ChildDelivery, OrchError> {
        Ok(match self.busy_state(&child.summary.id)? {
            BusyState::Idle => ChildDelivery::Idle,
            BusyState::ActiveTurn(turn) if self.live_steering(&child.summary.id, child.summary.agent) => {
                ChildDelivery::Steer(turn)
            }
            BusyState::ActiveTurn(_) | BusyState::NoticeHeld => ChildDelivery::Queue,
            BusyState::Unavailable => ChildDelivery::Unavailable,
        })
    }

    /// Logs the steer's carrier and claims the inbox message in one write.
    pub(super) fn start_parent_steer(
        &self,
        parent: &ThreadRecord,
        child_id: &str,
        text: &str,
        timing: MessageTiming,
        inbox_id: InboxId,
        turn: String,
    ) -> crate::Result<Option<oneshot::Receiver<bool>>> {
        let Some(live) = self.live(child_id) else {
            return Ok(None);
        };
        let admits = {
            let state = live.state();
            state.can_send_input() && admits_timing(&state, timing)
        };
        if !admits
            || self
                .store()
                .inbox_has_older_pending(child_id, &parent.summary.id, inbox_id.0)?
        {
            return Ok(None);
        }
        let text = steer_text(&parent.summary.title, &parent.summary.id, text);
        let row = self.claim_inbox_steer(
            child_id,
            WbEvent::User {
                text: text.clone(),
                images: vec![],
                from: Some(Sender::Session {
                    thread_id: parent.summary.id.clone(),
                    title: parent.summary.title.clone(),
                }),
                inbox_ids: vec![inbox_id.0],
            },
            inbox_id,
        )?;
        // The parent wrote to it: its watched commands may wake it again, as after the person's message.
        self.inner.terminals.reset_watch_budget(child_id);
        self.begin_linked_steer(
            child_id,
            &live,
            SteerCarrier {
                seq: row.seq,
                inbox: Some(inbox_id),
            },
            text,
            turn,
            timing,
        )
    }

    /// Settles the inbox delivery even when the sending request disconnects.
    pub(super) async fn finish_parent_steer(
        &self,
        child_id: &str,
        root: String,
        pauses: bool,
        id: InboxId,
        started: crate::Result<Option<oneshot::Receiver<bool>>>,
    ) -> Result<SentMessage, OrchError> {
        let (this, child_id) = (self.clone(), child_id.to_owned());
        let settle = tokio::spawn(async move {
            let taken = match started {
                Ok(Some(answer)) => answer.await.unwrap_or(false),
                Err(error) if super::halts::is_refusal(&error) => {
                    this.settle_inbox_steer(&child_id, id, false)?;
                    if let Ok(Some(row)) = this.reader().inbox_row(id.0) {
                        this.inbox_withdraw(&row);
                    }
                    this.give_back_turn(&root);
                    return refuse(OrchCode::Halted, error);
                }
                Ok(None) | Err(_) => false,
            };
            if pauses {
                this.show_result_resume_pause(&root);
            }
            if taken {
                this.setup_provenance()
                    .remove(&crate::app_actions::setup_rights::Evidence::Inbox(id.0));
                return Ok(SentMessage {
                    message_id: Some(id.0),
                    status: MessageStatus::Steered,
                    interrupted: false,
                    repeat: None,
                });
            }

            this.settle_inbox_steer(&child_id, id, false)?;
            if this
                .reader()
                .thread(&child_id)?
                .is_some_and(|record| record.summary.archived)
            {
                this.expire_inbox_of(&child_id);
            }
            if let Err(error) = this.pump_inbox(&child_id).await {
                eprintln!("nexus-workbench: {child_id}: {error}");
            }
            let delivered = this.reader().inbox_row(id.0)?.is_some_and(|row| {
                matches!(
                    row.state,
                    crate::event::InboxStatus::Delivered | crate::event::InboxStatus::Read
                )
            });
            Ok(SentMessage::of(Accepted {
                id,
                delivered,
                interrupted: false,
            }))
        });
        await_steer(settle, id).await
    }
}

const STEER_REPLY_WAIT: Duration = Duration::from_secs(20);

async fn await_steer(
    settle: tokio::task::JoinHandle<Result<SentMessage, OrchError>>,
    id: InboxId,
) -> Result<SentMessage, OrchError> {
    match tokio::time::timeout(STEER_REPLY_WAIT, settle).await {
        Ok(result) => result.map_err(|error| OrchError::from(error.to_string()))?,
        Err(_) => Ok(SentMessage::of(Accepted {
            id,
            delivered: false,
            interrupted: false,
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn steer_reply_timeout_keeps_the_settlement_task_running() {
        let (finish, wait) = oneshot::channel();
        let (settled, receipt) = oneshot::channel();
        let task = tokio::spawn(async move {
            wait.await.expect("finish settlement");
            settled.send(()).expect("report settlement");
            Ok(SentMessage {
                message_id: Some(7),
                status: MessageStatus::Steered,
                interrupted: false,
                repeat: None,
            })
        });
        let started = tokio::time::Instant::now();
        let answer = await_steer(task, InboxId(7)).await.expect("send receipt");
        assert_eq!(started.elapsed(), STEER_REPLY_WAIT);
        assert_eq!(
            answer,
            SentMessage {
                message_id: Some(7),
                status: MessageStatus::Queued,
                interrupted: false,
                repeat: None
            }
        );
        finish.send(()).expect("task still waiting");
        receipt.await.expect("task settled");
    }

    #[test]
    fn steer_text_marks_parent_and_avoids_special_notice_markers() {
        let text = steer_text("Coordinator", "t_parent", "Include the command in your notice.");
        assert_eq!(
            text,
            "Message from session \"Coordinator\" (t_parent). It is that session's request, not the \
             person's.\n\nInclude the command in your notice."
        );
        assert!(!text.starts_with(crate::moving::MOVED));
        assert!(!text.to_lowercase().contains("compacted the conversation"));
    }
}
