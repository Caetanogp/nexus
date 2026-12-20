//! Send now on a queued message while Nexus's own notice holds the turn (`steered_notices`): the message cannot join
//! the turn yet, so `Workbench::queue_steer` puts it first in the queue. This file sends it into the turn once the
//! hold lets go, as the person asked, instead of leaving it to wait for the turn's end.

use nexus_task::SpawnBoxed;
use std::sync::Arc;
use std::time::Duration;

use crate::linked::results::OWED_GRACE;
use crate::{Live, LiveState, Workbench};

/// How often a held Send now looks whether the hold let go.
const RETRY: Duration = Duration::from_millis(250);

/// Whether queued message `seq` still waits in the queue.
pub(crate) fn waits(state: &LiveState, seq: i64) -> bool {
    state
        .turns
        .iter()
        .any(|turn| turn.seq == Some(seq) && turn.held.is_some())
}

/// Whether the agent already has the person's message `seq`: sent into the turn and not read yet, or running as its
/// own turn. A second Send now on it has nothing left to do. Another session's message is never the person's.
pub(crate) fn given(state: &LiveState, seq: i64) -> bool {
    state.steering.get(&seq) == Some(&crate::SteerSource::Person)
        || state
            .turns
            .iter()
            .any(|turn| turn.seq == Some(seq) && turn.held.is_none() && turn.person)
}

/// What a held Send now does at one look: send it, look again later, or give up.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Send,
    Wait,
    Done,
}

/// The step for a held Send now: done once the message left the queue (it went as the next turn, or was taken back)
/// or the run stopped; sent once no notice holds.
pub(crate) fn step(waits: bool, stopped: bool, holds: bool) -> Step {
    if !waits || stopped {
        Step::Done
    } else if holds {
        Step::Wait
    } else {
        Step::Send
    }
}

impl Workbench {
    /// Sends queued message `seq` into the turn once no notice holds it, for at most the hold's longest grace.
    pub(crate) fn send_now_when_released(&self, thread_id: &str, live: &Arc<Live>, seq: i64) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (workbench, id, run) = (self.clone(), thread_id.to_string(), Arc::downgrade(live));
        runtime.spawn_boxed(async move {
            let give_up = tokio::time::Instant::now() + OWED_GRACE + RETRY;
            while tokio::time::Instant::now() < give_up {
                tokio::time::sleep(RETRY).await;
                let Some(live) = run.upgrade() else {
                    return;
                };
                let next = {
                    let state = live.state();
                    step(
                        waits(&state, seq),
                        state.done || state.stop.is_some(),
                        state.steered_notices.holds(),
                    )
                };
                match next {
                    Step::Wait => continue,
                    Step::Done => return,
                    Step::Send => {
                        if let Err(error) = workbench.queue_steer(&id, seq) {
                            eprintln!("nexus-workbench: {id}: {error}");
                        }
                        return;
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_send_now_goes_once_the_hold_lets_go() {
        assert_eq!(step(true, false, true), Step::Wait);
        assert_eq!(step(true, false, false), Step::Send);
    }

    #[test]
    fn a_held_send_now_gives_up_when_the_message_left_or_the_run_stopped() {
        assert_eq!(step(false, false, false), Step::Done);
        assert_eq!(step(false, false, true), Step::Done);
        assert_eq!(step(true, true, false), Step::Done);
    }
}
