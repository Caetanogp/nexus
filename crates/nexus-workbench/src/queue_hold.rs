//! The queue holds while the person rewrites a queued message. Edit on a queued row holds it (`Workbench::queue_hold`);
//! Save (`queue_edit`) or Cancel lets it go. While any queued message is being rewritten, a turn that ends starts no
//! queued message: the run pauses with its queue intact, shown as idle, so the old text never goes out mid-edit. Once
//! no message is being rewritten, or the person sends one now, the first queued message starts as it would have at
//! the turn's end.
//!
//! A paused run has no turn under way: a follow-up sent meanwhile waits in the queue behind the others, an Interrupt
//! has nothing to stop, and a linked session's results wait as they do behind any queued message.

use std::time::Instant;

use crate::event::WbEvent;
use crate::{Live, LiveState, Result, Workbench};

/// Whether queued input waits for a rewrite or an agent's notice follow-up.
pub(crate) fn parks(state: &LiveState) -> bool {
    state.can_send_input()
        && state.turns.front().is_some_and(|turn| turn.held.is_some())
        && (state.steered_notices.holds() || state.turns.iter().any(|turn| turn.editing))
}

pub(crate) fn can_submit_command(state: &LiveState) -> bool {
    state.can_send_input() && (state.idle() || state.steered_notices.holds())
}

/// Record queued inputs parked at the end of the source turn.
pub(crate) fn mark_notice_hold(state: &mut LiveState) -> Vec<i64> {
    state
        .turns
        .iter_mut()
        .filter_map(|turn| {
            let seq = turn
                .seq
                .filter(|_| turn.person && turn.held.is_some() && !turn.parked_for_notice)?;
            turn.parked_for_notice = true;
            Some(seq)
        })
        .collect()
}

/// Put a queued input at the front of the waiting messages.
pub(crate) fn to_position(state: &mut LiveState, at: usize, position: usize) {
    if let Some(mut turn) = state.turns.remove(at) {
        turn.editing = false;
        state.turns.insert(position, turn);
    }
}

pub(crate) fn to_front(state: &mut LiveState, at: usize) {
    to_position(state, at, 0);
}

impl Workbench {
    /// A paused queue moves on: its first message starts, unless a message is still being rewritten (`force`: the
    /// person sent the first one now). With nothing left in it, the run is idle.
    pub(crate) fn resume_queue(&self, thread_id: &str, live: &Live, force: bool) -> Result<()> {
        let turn_order = live.turn_order();
        let (turn_id, first, cleared_halt, released) = {
            let mut state = live.state();
            if !state.paused || !state.can_send_input() || state.steered_notices.holds() {
                return Ok(());
            }
            if !force && state.turns.iter().any(|turn| turn.editing) {
                return Ok(());
            }
            state.paused = false;
            let Some(turn) = state.turns.front_mut() else {
                drop(state);
                drop(turn_order);
                // The person's queue is empty: the inbox may go (`linked::inbox`).
                self.poke_inbox(thread_id);
                return self.refresh_status(thread_id, live);
            };
            turn.started = Instant::now();
            let (turn_id, seq, held, person) = (turn.id.clone(), turn.seq, turn.held.take(), turn.person);
            // The person's message begins its turn, as at a turn's end: an Interrupt since it was sent holds no longer.
            let released = seq.filter(|_| turn.parked_for_notice);
            if released.is_some() {
                state.owed = 0;
            }
            let cleared_halt = person && self.person_turn_begins(thread_id);
            let first = held.is_some_and(|say| state.line_up(seq, say));
            (turn_id, first, cleared_halt, released)
        };
        // Sent even when the log write fails: left at the front of the line, it would hold every later message back.
        let started = (|| -> Result<_> {
            if let Some(seq) = released {
                self.append_from(thread_id, live, WbEvent::QueueNoticeHold { seq, held: false })?;
            }
            self.append_from(thread_id, live, WbEvent::TurnStart { turn_id })
        })();
        drop(turn_order);
        if cleared_halt {
            self.arm_live_result_resume(thread_id, live);
        }
        let started = started.and_then(|_| self.refresh_status(thread_id, live));
        let sent = if first {
            self.send_lined_up(thread_id, live)
        } else {
            Ok(())
        };
        started?;
        sent
    }
}

#[cfg(test)]
mod tests;
