use std::sync::Arc;

use super::{MessageTiming, steer::ChildDelivery};
use crate::driver::Say;
use crate::{DeferredInterrupt, InterruptSource, Live, LiveState, Turn, TurnPhase, Workbench};

pub(super) fn next_turn(timing: MessageTiming, delivery: &ChildDelivery) -> bool {
    match (timing, delivery) {
        (MessageTiming::Interrupt, ChildDelivery::Steer(_) | ChildDelivery::Queue | ChildDelivery::Unavailable) => true,
        (MessageTiming::Normal, _) | (MessageTiming::Interrupt, ChildDelivery::Idle) => false,
    }
}

/// The exact turn a parent saw before accepting its inbox message.
pub(super) struct ChildTurn {
    live: Arc<Live>,
    id: String,
}

impl ChildTurn {
    pub(super) fn capture(live: Arc<Live>) -> Option<Self> {
        let id = current_turn(&mut live.state(), None)?.id.clone();
        Some(Self { live, id })
    }

    /// Requests cancellation on the same protocol used by the person's Interrupt button.
    pub(super) fn interrupt(self, workbench: &Workbench, thread_id: &str) -> bool {
        let wait = workbench.wait_id(thread_id);
        let armed = {
            let mut state = self.live.state();
            if state.interrupt_after_release.is_some() {
                return false;
            }
            let Some(turn) = current_turn(&mut state, Some(&self.id)) else {
                return false;
            };
            if turn.phase == TurnPhase::Waiting {
                if workbench.message_refusal(thread_id).is_some() {
                    return false;
                }
                state.interrupt_after_release = Some(DeferredInterrupt {
                    turn_id: self.id.clone(),
                    source: InterruptSource::Child,
                });
                true
            } else {
                false
            }
        };
        let cut_wait = || workbench.cut_wait_if(thread_id, |current| wait == Some(current));
        if armed {
            cut_wait();
            return true;
        }
        send_interrupt(
            workbench,
            thread_id,
            &self.live,
            |state| request_active_interrupt(workbench, thread_id, state, &self.id),
            cut_wait,
        )
    }
}

pub(crate) fn interrupt_released(workbench: &Workbench, thread_id: &str, live: &Live, id: &str) {
    send_interrupt(
        workbench,
        thread_id,
        live,
        |state| {
            if state
                .interrupt_after_release
                .as_ref()
                .is_none_or(|deferred| deferred.turn_id != id)
            {
                return false;
            }
            // A previous prompt can finish while its sender is still draining the line.
            if state
                .turns
                .front()
                .is_some_and(|turn| turn.id == id && turn.phase == TurnPhase::Waiting)
            {
                return false;
            }
            let Some(deferred) = state.interrupt_after_release.take() else {
                return false;
            };
            match deferred.source {
                InterruptSource::Child => request_active_interrupt(workbench, thread_id, state, id),
                InterruptSource::Person | InterruptSource::Halt | InterruptSource::Spend(_) => {
                    if state.done || state.stop.is_some() {
                        return false;
                    }
                    let Some(turn) = state
                        .turns
                        .front_mut()
                        .filter(|turn| turn.phase == TurnPhase::Active && deferred.applies_to(turn))
                    else {
                        return false;
                    };
                    turn.phase = TurnPhase::InterruptRequested;
                    true
                }
            }
        },
        || {},
    );
}

fn request_active_interrupt(workbench: &Workbench, thread_id: &str, state: &mut LiveState, id: &str) -> bool {
    if state.interrupt_after_release.is_some() {
        return false;
    }
    let Some(turn) = current_turn(state, Some(id)) else {
        return false;
    };
    if turn.phase != TurnPhase::Active || workbench.message_refusal(thread_id).is_some() {
        return false;
    }
    turn.phase = TurnPhase::InterruptRequested;
    true
}

fn send_interrupt(
    workbench: &Workbench,
    thread_id: &str,
    live: &Live,
    ready: impl FnOnce(&mut LiveState) -> bool,
    sent: impl FnOnce(),
) -> bool {
    let request = live.next_request();
    let Some((_, outs)) = live.tell_if(Say::Interrupt { request }, |state, _| ready(state)) else {
        return false;
    };
    sent();
    if let Err(error) = workbench.outs(thread_id, live, outs) {
        eprintln!("nexus-workbench: {thread_id}: {error}");
    }
    true
}

fn current_turn<'a>(state: &'a mut LiveState, expected: Option<&str>) -> Option<&'a mut Turn> {
    if !state.spawned || state.done || state.stop.is_some() || state.paused {
        return None;
    }
    state.turns.front_mut().filter(|turn| can_interrupt(turn, expected))
}

fn can_interrupt(turn: &Turn, expected: Option<&str>) -> bool {
    !turn.person
        && matches!(turn.phase, TurnPhase::Waiting | TurnPhase::Active)
        && expected.is_none_or(|id| turn.id == id)
}

#[cfg(test)]
#[path = "child_interrupt_tests.rs"]
mod tests;
