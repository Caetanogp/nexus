//! Lead turn interruption ordered with turn start and completion.

use crate::draft_boundary::ReplyStop;
use crate::event::NoticeKind;
use crate::{DeferredInterrupt, InterruptSource, Live, LiveState, Result, StopReason, TurnPhase, Workbench, linked};

impl Workbench {
    /// Interrupt the current turn. A spend trip targets only the automatic turn that exceeded its cap.
    pub(super) fn stop_turn(&self, thread_id: &str, source: InterruptSource) -> Result<()> {
        let Some(live) = self.live(thread_id) else {
            return Ok(());
        };
        // The person's message queued behind the last turn is held for that turn's checkpoint: the turn the person meant
        // to stop has ended. Their message runs, its stream untouched, and its turn lifts the halt as it begins, as it
        // does at the turn's end (`Out::Result`). Any other interrupt, and the person's on a message sent after that turn
        // ended, goes out right after the message (below), so it still stops the turn the message starts.
        let turn = {
            let state = live.state();
            if !can_stop(&state, &source) {
                return Ok(());
            }
            // Not when the run is stopping: that message never runs, and a Stop's halt must hold.
            if matches!(source, InterruptSource::Person)
                && state.spawned
                && state.releasing
                && state.release_queued
                && state.turns.front().is_some_and(|turn| turn.person)
            {
                let cleared_halt = self.person_turn_begins(thread_id);
                drop(state);
                if cleared_halt {
                    self.arm_live_result_resume(thread_id, &live);
                }
                return Ok(());
            }
            state.turns.front().map(|turn| turn.id.clone())
        };
        let Some((spawned, held)) = self.prepare_turn_stop(thread_id, &live, turn.as_deref(), &source) else {
            return Ok(());
        };
        if matches!(source, InterruptSource::Spend(_))
            && let Err(error) = self.append_from(
                thread_id,
                &live,
                NoticeKind::SpendStop.notice(linked::spend::STOP_NOTICE),
            )
        {
            eprintln!("nexus-workbench: {thread_id}: {error}");
        }
        // Still starting: the agent has not read the message (it may not even be recorded yet), and would only get the
        // interrupt after it. Cancel the launch instead.
        if !spawned {
            self.stop_live(&live, StopReason::Stop, None);
            return Ok(());
        }
        let Some(turn) = turn else {
            return Ok(());
        };
        if !held {
            source.interrupt(&live, &turn);
        }
        let this = self.clone();
        let grace = self.config().interrupt_grace;
        nexus_task::spawn(async move {
            tokio::time::sleep(grace).await;
            this.stop_live(&live, StopReason::Stop, Some((&turn, &source)));
        });
        Ok(())
    }

    /// Confirm the captured turn in the same order as turn start and completion.
    pub(super) fn prepare_turn_stop(
        &self,
        thread_id: &str,
        live: &Live,
        turn: Option<&str>,
        source: &InterruptSource,
    ) -> Option<(bool, bool)> {
        let _order = live.turn_order();
        let prepared = self.with_reply_producer(thread_id, live, |state, producer| {
            let front = state.turns.front();
            if !can_stop(state, source) || front.map(|turn| turn.id.as_str()) != turn {
                return None;
            }
            let held = state.spawned
                && front.is_some_and(|turn| {
                    turn.phase == TurnPhase::Waiting
                        || state
                            .interrupt_after_release
                            .as_ref()
                            .is_some_and(|deferred| deferred.turn_id == turn.id)
                });
            if let Some(id) = turn.filter(|_| held)
                && (state
                    .interrupt_after_release
                    .as_ref()
                    .is_none_or(|deferred| matches!(deferred.source, InterruptSource::Child))
                    || matches!(source, InterruptSource::Person))
            {
                state.interrupt_after_release = Some(DeferredInterrupt {
                    turn_id: id.to_owned(),
                    source: source.clone(),
                });
            }
            state.spend_notice_pending |= matches!(source, InterruptSource::Spend(_));
            self.stop_reply_input(thread_id, producer, state, ReplyStop::Lead);
            Some((state.spawned, held))
        })??;
        // Its wait ends, and what it carried goes back (linked interrupt).
        self.cut_wait(thread_id);
        Some(prepared)
    }
}

fn can_stop(state: &LiveState, source: &InterruptSource) -> bool {
    state.can_send_input() && !state.paused && source.applies_to(state.turns.front())
}
