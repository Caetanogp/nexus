//! A turn that a host restart cut resumes once, by itself ([`Config::resume_cut_turns`](crate::Config)): a cloud
//! machine that reboots mid-turn would otherwise wait for the person to type "continue".
//!
//! A restart ends a cut turn one of two ways. A hard death (OOM, a kernel panic) leaves the session running, and
//! `recover` ends the turn with [`CLOSED_NOTICE`]. A clean stop (a reboot, the pre-stop hook) ends it with
//! [`QUIT_NOTICE`]. [`should_resume`] reads the log after either and decides.

use std::time::Duration;

use crate::event::{StoredEvent, ThreadStatus, TurnStatus, WbEvent};
use crate::{CONTINUE, SendContext, Workbench, now_ms};

/// What `recover` says on a session that was working when the host died.
pub(crate) const CLOSED_NOTICE: &str = "Nexus closed while this session was working.";
/// What a clean stop says on a session it cut mid-turn.
pub(crate) const QUIT_NOTICE: &str = "Stopped when Nexus quit.";
/// What the session says when it resumes its turn by itself.
pub(crate) const RESUME_NOTICE: &str = "The machine restarted; resuming your turn.";

/// A turn cut longer ago than this stays cut: a machine stopped mid-turn and woken days later does not go on alone.
const RESUME_WITHIN: Duration = Duration::from_secs(2 * 60 * 60);
/// No resume this soon after the last one: a resumed turn that kills the machine again does not loop.
const RESUME_COOLDOWN: Duration = Duration::from_secs(10 * 60);
/// At most this many resumes between two of the person's messages.
const MAX_RESUMES: usize = 3;

fn ms(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

/// Whether the session's last turn, cut by a host restart, resumes now. `halted`: the person stopped or interrupted
/// it (`Halt`), so it never does.
pub(crate) fn should_resume(events: &[StoredEvent], halted: bool, now: i64) -> bool {
    if halted {
        return false;
    }
    let mut ended_interrupted = false;
    let mut cut = false;
    let mut last_work = None;
    let mut resumes = 0;
    let mut last_resume = None;
    // The `User` row of a resume follows its notice: it is not the person's message.
    let mut resume_message_next = false;
    for stored in events {
        match &stored.event {
            WbEvent::TurnEnd { status, .. } => {
                ended_interrupted = *status == TurnStatus::Interrupted;
                cut = false;
            }
            WbEvent::Notice { text } if text == RESUME_NOTICE => {
                resumes += 1;
                last_resume = Some(stored.at);
                resume_message_next = true;
            }
            WbEvent::Notice { text } if text == CLOSED_NOTICE || text == QUIT_NOTICE => {
                cut |= ended_interrupted;
            }
            // Other notices, expired approvals and the like come with the end, not with the agent's work.
            WbEvent::Notice { .. } | WbEvent::ApprovalResolved { .. } => {}
            event => {
                if let WbEvent::User { from: None, .. } = event
                    && !std::mem::take(&mut resume_message_next)
                {
                    resumes = 0;
                    last_resume = None;
                }
                if matches!(event, WbEvent::User { .. } | WbEvent::TurnStart { .. }) {
                    ended_interrupted = false;
                    cut = false;
                }
                last_work = Some(stored.at);
            }
        }
    }
    cut && last_work.is_some_and(|at| now - at <= ms(RESUME_WITHIN))
        && resumes < MAX_RESUMES
        && last_resume.is_none_or(|at| now - at >= ms(RESUME_COOLDOWN))
}

impl Workbench {
    /// At startup, once sessions are recovered: resumes each top-level session whose turn a restart cut, when
    /// [`should_resume`] says so. Only with [`Config::resume_cut_turns`](crate::Config) on.
    pub(crate) fn resume_cut_turns(&self) {
        let config = self.config();
        if !config.resume_cut_turns {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let now = now_ms();
        let threads = match self.reader().threads(&config.scope) {
            Ok(threads) => threads,
            Err(error) => {
                eprintln!("nexus-workbench: could not read sessions to resume: {error}");
                return;
            }
        };
        for record in threads {
            let summary = &record.summary;
            if summary.status != ThreadStatus::Interrupted
                || summary.archived
                || summary.parent_thread_id.is_some()
                || now - summary.updated_at > ms(RESUME_WITHIN)
            {
                continue;
            }
            let id = summary.id.clone();
            let Ok(events) = self.reader().events_after(&id, 0) else {
                continue;
            };
            if !should_resume(&events, crate::linked::Halt::of(&record).is_some(), now) {
                continue;
            }
            if let Err(error) = self.append(
                &id,
                WbEvent::Notice {
                    text: RESUME_NOTICE.into(),
                },
            ) {
                eprintln!("nexus-workbench: {id}: {error}");
                continue;
            }
            let this = self.clone();
            runtime.spawn(async move {
                let sent = this
                    .send_with(&id, CONTINUE, vec![], None, false, SendContext::default())
                    .await;
                if let Err(error) = sent {
                    eprintln!("nexus-workbench: {id}: the cut turn could not resume: {error}");
                    let _ = this.append(
                        &id,
                        WbEvent::Error {
                            text: "Nexus could not resume the turn.".into(),
                            detail: Some(error.to_string()),
                        },
                    );
                }
            });
        }
    }
}

#[cfg(test)]
#[path = "restart_resume_tests.rs"]
mod tests;
