//! A turn that a host restart cut resumes once, by itself ([`Config::resume_cut_turns`](crate::Config)): a cloud
//! machine that reboots mid-turn, or a desktop app quit, crashed or updated mid-turn, would otherwise wait for the
//! person to type "continue".
//!
//! A restart ends a cut turn one of two ways. A hard death (OOM, a kernel panic) leaves the session running, and
//! `recover` ends the turn with [`closed_notice`]. A clean stop ends it with [`stop_notice`]: the machine's own
//! shutdown (a reboot, sleep, the pre-stop hook) says the machine stopped, the app quitting says Nexus quit.
//! [`should_resume`] reads the log after any of them and decides. It reads each notice's kind, not its words.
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

use nexus_task::SpawnBoxed;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crate::event::notice::legacy;
use crate::event::{Cut, Decision, NoticeKind, Resumed, StoredEvent, ThreadStatus, TurnStatus, WbEvent};
use crate::{ByNexus, CONTINUE, SendContext, UpdateActivity, Workbench, now_ms};

/// What `recover` says on a session that was working when the host died.
const CLOSED_NOTICE: &str = "Nexus closed while this session was working.";
/// What the app quitting says on a session it cut mid-turn.
pub(crate) const QUIT_NOTICE: &str = "Stopped when Nexus quit.";
/// What the machine's own shutdown says on a session it cut mid-turn: on a cloud machine Nexus did not quit.
pub(crate) const MACHINE_STOP_NOTICE: &str = "Stopped when this machine shut down.";

/// The notice `recover` writes on a session that was working when the host died.
pub(crate) fn closed_notice() -> WbEvent {
    NoticeKind::Cut { by: Cut::Closed }.notice(CLOSED_NOTICE)
}

/// The notice a clean stop writes on a session it cut mid-turn. `machine`: the machine shut down under the host.
pub(crate) fn stop_notice(machine: bool) -> WbEvent {
    if machine {
        NoticeKind::Cut { by: Cut::MachineStop }.notice(MACHINE_STOP_NOTICE)
    } else {
        NoticeKind::Cut { by: Cut::Quit }.notice(QUIT_NOTICE)
    }
}

/// Which stop cut the turn, when the row says a stop of the host cut it.
fn cut_by(event: &WbEvent) -> Option<Cut> {
    match event.notice_kind() {
        Some(NoticeKind::Cut { by }) => Some(by),
        _ => None,
    }
}

/// The resume of the turn the log's last stop cut: the machine restarted when the machine's shutdown cut it, else
/// Nexus did.
fn resume_notice(events: &[StoredEvent]) -> WbEvent {
    let last_cut = events.iter().rev().find_map(|stored| cut_by(&stored.event));
    if last_cut == Some(Cut::MachineStop) {
        NoticeKind::Resumed {
            after: Resumed::MachineRestart,
        }
        .notice(MACHINE_RESUME_NOTICE)
    } else {
        NoticeKind::Resumed {
            after: Resumed::Restart,
        }
        .notice(RESUME_NOTICE)
    }
}
/// What the session says when it resumes its turn by itself.
pub(crate) const RESUME_NOTICE: &str = "Nexus restarted; resuming your turn.";
/// What the session says when it resumes a turn that the machine's own shutdown cut ([`MACHINE_STOP_NOTICE`]).
pub(crate) const MACHINE_RESUME_NOTICE: &str = "The machine restarted; resuming your turn.";

/// What the session says when its agent crashed mid-turn and the turn resumes by itself. The exit code goes to the
/// log, not to the person: it tells them nothing they can act on.
pub(crate) fn crash_notice(agent: &str) -> WbEvent {
    NoticeKind::Resumed { after: Resumed::Crash }.notice(format!("{agent} stopped unexpectedly. Resuming your turn."))
}

/// The row says the session resumed by itself: after a restart, or after a crash.
pub(crate) fn is_resume(event: &WbEvent) -> bool {
    event.notice_kind().is_some_and(|kind| kind.resumed())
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
            event if cut_by(event).is_some() => {
                cut |= ended_interrupted;
                // A turn that waited for the person's answer was work until the stop: an approval holds the machine
                // ([`crate::lease::Work::Approval`]), so the wait may be long. `recover` writes its expiries at the
                // next start, not at the stop: its turn counts from its last event.
                if let Some(at) = expired.take()
                    && cut_by(event) != Some(Cut::Closed)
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
            event if is_resume(event) => {
                resumes += 1;
                last_resume = Some(stored.at);
                resume_message_next = true;
            }
            WbEvent::User { from: None, text, .. } => {
                if !(std::mem::take(&mut resume_message_next) && legacy::resume_message(text)) {
                    resumes = 0;
                    last_resume = None;
                }
            }
            _ => resume_message_next = false,
        }
    }
    resumes < MAX_RESUMES && last_resume.is_none_or(|at| now - at >= ms(RESUME_COOLDOWN))
}

/// Which of `owed`, the session's owed messages (seq, when logged), no event in `events` settled. A host that died
/// between a settling event and its table write leaves such a row.
fn still_owed(events: &[StoredEvent], owed: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let settled: HashSet<i64> = events
        .iter()
        .filter_map(|stored| match stored.event {
            WbEvent::QueueCancel { seq } | WbEvent::QueueDelivered { seq } | WbEvent::QueueDropped { seq } => Some(seq),
            _ => None,
        })
        .collect();
    owed.iter().copied().filter(|(seq, _)| !settled.contains(seq)).collect()
}

/// Whether a restart sends the person's owed messages `owed` (seq, when logged) on by itself: as a cut turn resumes,
/// only with `resume` on ([`Config::resume_cut_turns`](crate::Config)), in a top-level session that is not dormant (archived or settled)
/// or `halted`, and for messages younger than [`RESUME_WITHIN`].
fn requeues_owed(
    record: &crate::store::ThreadRecord,
    owed: &[(i64, i64)],
    resume: bool,
    halted: bool,
    now: i64,
) -> bool {
    let summary = &record.summary;
    resume
        && !halted
        && !summary.dormant()
        && summary.parent_thread_id.is_none()
        && owed.iter().all(|(_, at)| now - at <= ms(RESUME_WITHIN))
}

impl Workbench {
    /// At startup, once sessions are recovered: resumes each top-level session whose turn a restart cut, when
    /// [`should_resume`] says so, with [`Config::resume_cut_turns`](crate::Config) on. The person's messages the agent
    /// was owed ([`crate::queued_turns`]) follow the resumed turn, or start one, under the same rule
    /// ([`requeues_owed`]). Otherwise they are dropped, and the session says so.
    pub(crate) fn resume_cut_turns(&self) {
        let config = self.config();
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let now = now_ms();
        let mut owed: HashMap<String, Vec<(i64, i64)>> = match self.store().owed_turns() {
            Ok(owed) => owed.into_iter().collect(),
            Err(error) => {
                eprintln!("nexus-workbench: could not read the messages owed to agents: {error}");
                HashMap::new()
            }
        };
        if !config.resume_cut_turns && owed.is_empty() {
            return;
        }
        let threads = match self.reader().threads(&config.scope) {
            Ok(threads) => threads,
            Err(error) => {
                eprintln!("nexus-workbench: could not read sessions to resume: {error}");
                return;
            }
        };
        for record in threads {
            let summary = &record.summary;
            let id = summary.id.clone();
            let owed = owed.remove(&id).unwrap_or_default();
            let may_cut = config.resume_cut_turns
                && summary.status == ThreadStatus::Interrupted
                && !summary.dormant()
                && summary.parent_thread_id.is_none()
                && now - summary.updated_at <= ms(RESUME_WITHIN);
            if !may_cut && owed.is_empty() {
                continue;
            }
            let Ok(events) = self.reader().events_after(&id, 0) else {
                continue;
            };
            let halted = crate::linked::Halt::of(&record).is_some();
            let cut = may_cut && should_resume(&events, halted, now);
            let mut owed = still_owed(&events, &owed);
            if !owed.is_empty() && !requeues_owed(&record, &owed, config.resume_cut_turns, halted, now) {
                let seqs: Vec<i64> = owed.iter().map(|(seq, _)| *seq).collect();
                let dropped = self.drop_owed(&id, &seqs);
                let told = dropped.and_then(|count| self.unread(&id, count, "Nexus closed before the agent read"));
                if let Err(error) = told {
                    eprintln!("nexus-workbench: {id}: {error}");
                }
                owed.clear();
            }
            if !cut && owed.is_empty() {
                continue;
            }
            // Taken now, not in the task: the host's first status and heartbeat already count the resume as work. Held
            // until the send returns, when the turn's own hold counts it.
            let Ok(starting) = UpdateActivity::begin(self) else {
                continue;
            };
            // Logged now, before the send waits: a resume after an update sees it at once (`resume_after_update`).
            let notice = if cut {
                match self.append(&id, resume_notice(&events)) {
                    Ok(notice) => Some(notice.seq),
                    Err(error) => {
                        eprintln!("nexus-workbench: {id}: {error}");
                        continue;
                    }
                }
            } else {
                None
            };
            let this = self.clone();
            runtime.spawn_boxed(async move {
                let sent = match notice {
                    Some(notice) => this.continue_by_nexus(&id, ByNexus::Logged(notice)).await,
                    None => Ok(()),
                };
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
                // In the order the person sent them: each waits behind the turn before it.
                for (seq, _) in owed {
                    match this.send_again(&id, seq).await {
                        Ok(true) => continue,
                        Ok(false) => {}
                        Err(error) => {
                            eprintln!("nexus-workbench: {id}: message {seq} could not follow the restart: {error}");
                        }
                    }
                    let told = this
                        .drop_owed(&id, &[seq])
                        .and_then(|count| this.unread(&id, count, "Nexus closed before the agent read"));
                    if let Err(error) = told {
                        eprintln!("nexus-workbench: {id}: {error}");
                    }
                }
                // Let go once the resume and the owed messages are handed over: each turn holds its own from then.
                drop(starting);
            });
        }
    }

    /// Whether the top-level session whose agent just crashed mid-turn resumes by itself ([`should_resume_crash`]).
    /// Not a dormant (archived or settled) session, nor one the person halted.
    pub(crate) fn crash_resume_due(&self, thread_id: &str) -> bool {
        let Ok(record) = self.record(thread_id) else {
            return false;
        };
        if record.summary.dormant() || record.summary.parent_thread_id.is_some() {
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
        runtime.spawn_boxed(async move {
            // The person's Stop can land between the crash and this send. Look again before and after the send.
            let halted = |this: &Workbench| {
                this.record(&id)
                    .is_ok_and(|record| crate::linked::Halt::of(&record).is_some())
            };
            // Messages that will not follow are dropped, so a later restart does not send them either.
            let held = |this: &Workbench, seqs: &[i64]| {
                let told = this
                    .drop_owed(&id, seqs)
                    .and_then(|_| this.unread(&id, seqs.len(), "The agent stopped before it read"));
                if let Err(error) = told {
                    eprintln!("nexus-workbench: {id}: {error}");
                }
            };
            if halted(&this) {
                held(&this, &unread);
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
                held(&this, &unread);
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
                let unread = this
                    .drop_owed(&id, &unread)
                    .and_then(|_| this.unread(&id, unread.len(), "The agent stopped before it read"));
                let status = this.change(&id, |record| record.summary.status = ThreadStatus::Error);
                if let Err(error) = shown.and(unread).and(status) {
                    eprintln!("nexus-workbench: {id}: {error}");
                }
                return;
            }
            for seq in unread {
                if let Err(error) = this.send_again(&id, seq).await {
                    eprintln!("nexus-workbench: {id}: message {seq} could not follow the resumed turn: {error}");
                    let _ = this.drop_owed(&id, &[seq]);
                }
            }
        });
    }
}

#[cfg(test)]
#[path = "restart_resume_tests.rs"]
mod tests;
