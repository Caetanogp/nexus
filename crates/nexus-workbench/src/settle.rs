//! A message sent while the session's agent stops waits for that agent to leave, then starts the next one
//! (`Workbench::settle`). A stop that runs past its own deadline is ended with SIGKILL, and the message keeps waiting,
//! so the person never has to send it again.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{Result, Workbench, process};

/// How long a stop may take by itself: the stop's own grace, its SIGTERM grace, and a second to spare.
const STOP_WAIT: Duration = Duration::from_secs(process::GRACE.as_secs() + process::TERM_GRACE.as_secs() + 1);
/// After the kill: the output drain, and a few seconds for Gateway to hear the session ended.
const KILL_WAIT: Duration = Duration::from_secs(process::DRAIN.as_secs() + 5);

/// What a settle does at one look while the old agent is still there.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Wait,
    Kill,
    GiveUp,
}

/// The step at `waited` since the settle began, with `killed` telling whether the kill went already.
pub(crate) fn step(waited: Duration, killed: bool) -> Step {
    if !killed {
        if waited < STOP_WAIT { Step::Wait } else { Step::Kill }
    } else if waited < STOP_WAIT + KILL_WAIT {
        Step::Wait
    } else {
        Step::GiveUp
    }
}

impl Workbench {
    /// Waits until the session's agent, if it is stopping or ending, has left: a message must reach a fresh agent,
    /// not the closed input of one on its way out, nor start one while the old run still writes its last events.
    pub(crate) async fn settle(&self, thread_id: &str) -> Result<()> {
        let Some(old) = self.live(thread_id).filter(|live| !live.state().can_send_input()) else {
            return Ok(());
        };
        let began = Instant::now();
        let mut killed = false;
        while self.live(thread_id).is_some_and(|live| Arc::ptr_eq(&live, &old)) {
            match step(began.elapsed(), killed) {
                Step::Wait => {}
                Step::Kill => {
                    let (pid, reaped) = {
                        let state = old.state();
                        (state.pid, state.reaped)
                    };
                    // A reaped pid is never signalled: another process may have its number now.
                    if !reaped {
                        process::kill(pid);
                    }
                    killed = true;
                }
                Step::GiveUp => {
                    return Err("The agent did not stop. Quit and reopen Nexus, then send the message again.".into());
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_past_its_deadline_is_killed_and_the_message_keeps_waiting() {
        assert_eq!(step(Duration::ZERO, false), Step::Wait);
        assert_eq!(step(STOP_WAIT - Duration::from_millis(1), false), Step::Wait);
        // The old settle refused the message here.
        assert_eq!(step(STOP_WAIT, false), Step::Kill);
        assert_eq!(step(STOP_WAIT, true), Step::Wait);
        assert_eq!(step(STOP_WAIT + KILL_WAIT - Duration::from_millis(1), true), Step::Wait);
    }

    #[test]
    fn a_process_that_outlives_its_kill_ends_the_wait() {
        assert_eq!(step(STOP_WAIT + KILL_WAIT, true), Step::GiveUp);
    }
}
