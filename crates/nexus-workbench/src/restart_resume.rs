//! A turn that a host restart cut resumes once, by itself ([`Config::resume_cut_turns`](crate::Config)): a cloud
//! machine that reboots mid-turn, or a desktop app quit, crashed or updated mid-turn, would otherwise wait for the
//! person to type "continue".
//!
//! A restart ends a cut turn one of two ways. A hard death (OOM, a kernel panic) leaves the session running, and
//! `recover` ends the turn with [`CLOSED_NOTICE`]. A clean stop ends it with [`stop_notice`]'s text: the machine's own
//! shutdown (a reboot, sleep, the pre-stop hook) says the machine stopped, the app quitting says Nexus quit.
//! [`should_resume`] reads the log after any of them and decides.
//!
//! An agent process that crashes mid-turn resumes the same way, with the same limits ([`should_resume_crash`]): its
//! turn goes on with Continue, and the person's messages it never read follow as their own turns.
//!
//! Nexus resumes a turn in its own name. The agent reads Continue, and the log keeps the resume's notice in its place
//! (`SendContext::by_nexus`): the transcript never shows a message the person did not write.
//!
//! A resume is work from the moment the start decides it, before its turn begins: it holds the machine's lease
//! ([`crate::lease::Work::Starting`]). A cloud machine's first heartbeat says busy, so Gateway does not sleep the
//! machine that just woke to finish it.

use std::time::Duration;

use crate::driver::Say;
use crate::event::{Decision, StoredEvent, ThreadStatus, TurnStatus, WbEvent};
use crate::{ByNexus, CONTINUE, SendContext, StartTurn, UpdateActivity, Workbench, now_ms};

/// What `recover` says on a session that was working when the host died.
pub(crate) const CLOSED_NOTICE: &str = "Nexus closed while this session was working.";
/// What the app quitting says on a session it cut mid-turn.
pub(crate) const QUIT_NOTICE: &str = "Stopped when Nexus quit.";
/// What the machine's own shutdown says on a session it cut mid-turn: on a cloud machine Nexus did not quit.
pub(crate) const MACHINE_STOP_NOTICE: &str = "Stopped when this machine shut down.";

/// The notice a clean stop writes on a session it cut mid-turn. `machine`: the machine shut down under the host.
pub(crate) fn stop_notice(machine: bool) -> &'static str {
    if machine { MACHINE_STOP_NOTICE } else { QUIT_NOTICE }
}

/// Whether `text` says that a host stop cut the turn.
fn cut_notice(text: &str) -> bool {
    [CLOSED_NOTICE, QUIT_NOTICE, MACHINE_STOP_NOTICE].contains(&text)
}

/// What the resume of the turn the log's last stop cut says: the machine restarted when the machine's shutdown cut it,
/// else Nexus did.
fn resume_notice(events: &[StoredEvent]) -> &'static str {
    let last_cut = events.iter().rev().find_map(|stored| match &stored.event {
        WbEvent::Notice { text } if cut_notice(text) => Some(text.as_str()),
        _ => None,
    });
    if last_cut == Some(MACHINE_STOP_NOTICE) {
        MACHINE_RESUME_NOTICE
    } else {
        RESUME_NOTICE
    }
}
/// What the session says when it resumes its turn by itself.
pub(crate) const RESUME_NOTICE: &str = "Nexus restarted; resuming your turn.";
/// What the session says when it resumes a turn that the machine's own shutdown cut ([`MACHINE_STOP_NOTICE`]).
pub(crate) const MACHINE_RESUME_NOTICE: &str = "The machine restarted; resuming your turn.";

/// How the notice of a crash that resumes by itself ends ([`crash_notice`]).
const CRASH_RESUMING: &str = "Resuming your turn.";

/// What the session says when its agent crashed mid-turn and the turn resumes by itself. The exit code goes to the
/// log, not to the person: it tells them nothing they can act on.
pub(crate) fn crash_notice(agent: &str) -> String {
    format!("{agent} stopped unexpectedly. {CRASH_RESUMING}")
}

/// A notice that says the session resumed by itself: after a restart, or after a crash.
pub(crate) fn is_resume_notice(text: &str) -> bool {
    text == RESUME_NOTICE
        || text == MACHINE_RESUME_NOTICE
        // Older logs carry the exit code: "stopped unexpectedly (exit 3). Resuming your turn."
        || (text.contains(" stopped unexpectedly") && text.ends_with(CRASH_RESUMING))
}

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
    // When a clean stop expired an approval the turn waited on.
    let mut expired = None;
    for stored in events {
        match &stored.event {
            WbEvent::TurnEnd { status, .. } => {
                ended_interrupted = *status == TurnStatus::Interrupted;
                cut = false;
            }
            WbEvent::Notice { text } if cut_notice(text) => {
                cut |= ended_interrupted;
                // A turn that waited for the person's answer was work until the stop: an approval holds the machine
                // ([`crate::lease::Work::Approval`]), so the wait may be long. `recover` writes its expiries at the
                // next start, not at the stop: its turn counts from its last event.
                if let Some(at) = expired.take()
                    && text != CLOSED_NOTICE
                {
                    last_work = Some(at);
                }
            }
            WbEvent::ApprovalResolved {
                decision: Decision::Expired,
                ..
            } => expired = Some(stored.at),
            // Other notices, answered approvals and the like come with the end, not with the agent's work.
            WbEvent::Notice { .. } | WbEvent::ApprovalResolved { .. } => {}
            event => {
                if matches!(event, WbEvent::User { .. } | WbEvent::TurnStart { .. }) {
                    ended_interrupted = false;
                    cut = false;
                    expired = None;
                }
                last_work = Some(stored.at);
            }
        }
    }
    cut && last_work.is_some_and(|at| now - at <= ms(RESUME_WITHIN)) && resumes_left(events, now)
}

/// Whether the session's turn, which its agent's crash just cut, resumes now. `halted`: the person stopped or
/// interrupted it (`Halt`), so it never does. The same limits as a restart's resume, counted together: at most
/// [`MAX_RESUMES`] between two of the person's messages, and none within [`RESUME_COOLDOWN`] of the last one. So a
/// resumed turn that crashes again soon shows the crash instead.
pub(crate) fn should_resume_crash(events: &[StoredEvent], halted: bool, now: i64) -> bool {
    !halted && resumes_left(events, now)
}

/// Whether the session may resume by itself once more: the resumes since the person's last message are below
/// [`MAX_RESUMES`], and the last one was at least [`RESUME_COOLDOWN`] ago.
fn resumes_left(events: &[StoredEvent], now: i64) -> bool {
    let mut resumes = 0;
    let mut last_resume = None;
    // An older log has a resume's Continue as a `User` row right after its notice: it is not the person's message.
    let mut resume_message_next = false;
    for stored in events {
        match &stored.event {
            WbEvent::Notice { text } if is_resume_notice(text) => {
                resumes += 1;
                last_resume = Some(stored.at);
                resume_message_next = true;
            }
            WbEvent::User { from: None, text, .. } => {
                if !(std::mem::take(&mut resume_message_next) && text == CONTINUE) {
                    resumes = 0;
                    last_resume = None;
                }
            }
            _ => resume_message_next = false,
        }
    }
    resumes < MAX_RESUMES && last_resume.is_none_or(|at| now - at >= ms(RESUME_COOLDOWN))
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
            // Taken now, not in the task: the host's first status and heartbeat already count the resume as work. Held
            // until the send returns, when the turn's own hold counts it.
            let Ok(starting) = UpdateActivity::begin(self) else {
                continue;
            };
            // Logged now, before the send waits: a resume after an update sees it at once (`resume_after_update`).
            let notice = match self.append(
                &id,
                WbEvent::Notice {
                    text: resume_notice(&events).into(),
                },
            ) {
                Ok(notice) => notice.seq,
                Err(error) => {
                    eprintln!("nexus-workbench: {id}: {error}");
                    continue;
                }
            };
            let this = self.clone();
            runtime.spawn(async move {
                let sent = this.continue_by_nexus(&id, ByNexus::Logged(notice)).await;
                drop(starting);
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

    /// Whether the top-level session whose agent just crashed mid-turn resumes by itself ([`should_resume_crash`]).
    /// Not an archived session, nor one the person halted.
    pub(crate) fn crash_resume_due(&self, thread_id: &str) -> bool {
        let Ok(record) = self.record(thread_id) else {
            return false;
        };
        if record.summary.archived || record.summary.parent_thread_id.is_some() {
            return false;
        }
        let Ok(events) = self.reader().events_after(thread_id, 0) else {
            return false;
        };
        should_resume_crash(&events, crate::linked::Halt::of(&record).is_some(), now_ms())
    }

    /// Continue to the agent of session `thread_id`, in Nexus's name: `row` stands for it in the log.
    pub(crate) async fn continue_by_nexus(&self, thread_id: &str, row: ByNexus) -> crate::Result<()> {
        let context = SendContext {
            by_nexus: Some(row),
            ..SendContext::default()
        };
        self.send_with(thread_id, CONTINUE, vec![], None, false, context).await
    }

    /// After the crashed run ended (its notice is in the log at `notice`): Continue resumes the turn under that notice,
    /// then `unread`, the person's messages the crashed run never read, follow as they were sent. They are in the log
    /// already, so the person never sends them again. Only if Continue cannot start does the session show an error and
    /// count them unread.
    pub(crate) fn resume_crashed_turn(&self, thread_id: &str, unread: Vec<i64>, notice: i64) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let this = self.clone();
        let id = thread_id.to_string();
        runtime.spawn(async move {
            // The person's Stop can land between the crash and this send. Look again before and after the send.
            let halted = |this: &Workbench| {
                this.record(&id)
                    .is_ok_and(|record| crate::linked::Halt::of(&record).is_some())
            };
            let held = |this: &Workbench, count: usize| {
                if let Err(error) = this.unread(&id, count, "The agent stopped before it read") {
                    eprintln!("nexus-workbench: {id}: {error}");
                }
            };
            if halted(&this) {
                held(&this, unread.len());
                return;
            }
            // A message the person sent as the agent died starts a run of its own, and that run resumes the
            // conversation: no Continue then. The messages the crashed run never read still follow.
            let running = |this: &Workbench| this.live(&id).is_some_and(|live| !live.state().done);
            let sent = if running(&this) {
                Ok(())
            } else {
                this.continue_by_nexus(&id, ByNexus::Logged(notice)).await
            };
            let sent = match sent {
                Err(error) if error == crate::linked::inbox::BUSY => Ok(()),
                sent => sent,
            };
            if sent.is_ok() && halted(&this) {
                let _ = this.stop_turn(&id, crate::InterruptSource::Halt);
                held(&this, unread.len());
                return;
            }
            if let Err(error) = sent {
                eprintln!("nexus-workbench: {id}: the crashed turn could not resume: {error}");
                let shown = this.append(
                    &id,
                    WbEvent::Error {
                        text: "Nexus could not resume the turn.".into(),
                        detail: Some(error.to_string()),
                    },
                );
                let unread = this.unread(&id, unread.len(), "The agent stopped before it read");
                let status = this.change(&id, |record| record.summary.status = ThreadStatus::Error);
                if let Err(error) = shown.and(unread).and(status) {
                    eprintln!("nexus-workbench: {id}: {error}");
                }
                return;
            }
            for seq in unread {
                if let Err(error) = this.send_again(&id, seq).await {
                    eprintln!("nexus-workbench: {id}: message {seq} could not follow the resumed turn: {error}");
                }
            }
        });
    }

    /// Gives the person's logged message `seq` to the session's agent again, as it was sent: it waits behind the turn
    /// under way, as a message sent now would.
    async fn send_again(&self, thread_id: &str, seq: i64) -> crate::Result<bool> {
        let row = self
            .reader()
            .events_after(thread_id, seq - 1)?
            .into_iter()
            .find(|stored| stored.seq == seq);
        let Some(WbEvent::User {
            text,
            images,
            from: None,
            ..
        }) = row.map(|stored| stored.event)
        else {
            return Ok(false);
        };
        let record = self.record(thread_id)?;
        self.start(record, Say::User { text, images }, seq, StartTurn::PERSON, 0, None)
            .await
    }
}

#[cfg(test)]
#[path = "restart_resume_tests.rs"]
mod tests;
