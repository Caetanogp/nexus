//! What holds the computer awake: one [`Hold`] for each activity that runs now, with its session and kind. The app,
//! its background service and remote hosts all read work this way, so the app's keep-awake setting can choose which
//! kinds count. A hold carries no policy: the app decides what to do with it.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::event::{BackgroundKind, BackgroundWork, ThreadStatus, ThreadSummary};
use crate::{Workbench, now_ms, wake};

/// The kind of work that holds the computer awake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Activity {
    /// An agent's turn, its start, or a question it waits on the person for.
    Turn,
    /// A command left running past its turn, by the agent or in the shared terminal.
    Command,
    /// A wake-up the agent set (Claude Code's `ScheduleWakeup`), until its grace past its time.
    Wakeup,
    /// A sub-agent still running past its parent's turn, or a turn the agent owes.
    Subagent,
    /// A session waiting on sessions it started.
    Linked,
}

/// One activity that holds the computer awake now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hold {
    /// Its session. Empty for work no session owns, such as an app update.
    pub thread: String,
    /// Its session's title, for the person. Empty when unknown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session: String,
    pub activity: Activity,
    /// What it is, for the person: a command's text, a sub-agent's description or a wake-up's reason.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// When it began, epoch milliseconds. None when nobody saw it start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    /// When it stops holding by itself, epoch milliseconds: a wake-up's time plus its grace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

impl Hold {
    fn new(thread: &str, activity: Activity) -> Self {
        Hold {
            thread: thread.to_string(),
            session: String::new(),
            activity,
            title: String::new(),
            since: None,
            until: None,
        }
    }

    /// Names the same activity across reads: its session, kind, title and start.
    pub fn key(&self) -> String {
        format!(
            "{}\u{1f}{:?}\u{1f}{}\u{1f}{}",
            self.thread,
            self.activity,
            self.title,
            self.since.unwrap_or_default()
        )
    }
}

fn of_work(thread: &str, work: &BackgroundWork) -> Hold {
    Hold {
        title: work.title.clone(),
        since: work.started_at,
        ..Hold::new(
            thread,
            match work.kind {
                BackgroundKind::Shell => Activity::Command,
                BackgroundKind::Agent => Activity::Subagent,
            },
        )
    }
}

fn of_wake(thread: &str, wake: &crate::event::Wake, now: i64, grace: Duration) -> Option<Hold> {
    wake::may_come(wake.at, now, grace).then(|| Hold {
        title: wake.reason.clone(),
        since: Some(wake.set_at),
        until: Some(wake.at + grace.as_millis() as i64),
        ..Hold::new(thread, Activity::Wakeup)
    })
}

/// The holds a session's summary shows, as a remote host sends it: the app reads another machine's work this way.
/// `grace` is how long past its time a wake-up may still come.
pub fn of_summary(summary: &ThreadSummary, now: i64, grace: Duration) -> Vec<Hold> {
    let id = summary.id.as_str();
    let mut holds = Vec::new();
    if matches!(
        summary.status,
        ThreadStatus::Starting | ThreadStatus::Running | ThreadStatus::Approval
    ) {
        // A turn that waits on linked sessions is the wait.
        let activity = if summary.waits_on.is_empty() || summary.status == ThreadStatus::Approval {
            Activity::Turn
        } else {
            Activity::Linked
        };
        holds.push(Hold::new(id, activity));
    } else if !summary.waits_on.is_empty() {
        holds.push(Hold::new(id, Activity::Linked));
    }
    holds.extend(summary.background.iter().map(|work| of_work(id, work)));
    let agent_listed = summary.background.iter().any(|work| work.kind == BackgroundKind::Agent);
    if summary.in_background && !agent_listed {
        holds.push(Hold::new(id, Activity::Subagent));
    }
    holds.extend(summary.wake.as_ref().and_then(|wake| of_wake(id, wake, now, grace)));
    for hold in &mut holds {
        hold.session.clone_from(&summary.title);
    }
    holds
}

/// The grace a summary's wake-up gets when the reader does not know the host's: the workbench's default.
pub fn default_grace() -> Duration {
    wake::Timing::default().grace
}

impl Workbench {
    /// Whether an agent's own background work runs now in any session, while its turn runs too: a command it left
    /// running in the background, or a sub-agent. [`Workbench::holds`] folds that work into the turn's hold while a
    /// turn runs; a cloud machine's host needs it apart, because a turn that waits for the person's answer does not
    /// keep the machine up by itself, and the command it started still runs.
    pub fn agent_work_running(&self) -> bool {
        self.all_live().into_iter().any(|(_, live)| {
            let state = live.state();
            !state.done && (state.agents_running() || !crate::running_work::agent_running(&state).is_empty())
        })
    }

    /// Every activity that holds the computer awake now, in every organization. It covers
    /// [`Workbench::has_active_work`] and adds wake-ups the agents set.
    pub fn holds(&self) -> Vec<Hold> {
        let (now, grace) = (now_ms(), self.config().wake_timing.grace);
        let waiting = self.waiting_parents();
        let mut holds = Vec::new();
        for (id, live) in self.all_live() {
            let state = live.state();
            if state.done {
                continue;
            }
            if !state.initialized
                || !state.turns.is_empty()
                || !state.pending.is_empty()
                || !state.unsent.is_empty()
                || state.steered_notices.holds()
            {
                let linked = state.pending.is_empty() && waiting.contains(&id);
                holds.push(Hold::new(&id, if linked { Activity::Linked } else { Activity::Turn }));
            } else {
                holds.extend(
                    crate::running_work::agent_running(&state)
                        .iter()
                        .map(|work| of_work(&id, work)),
                );
                let listed = holds
                    .iter()
                    .any(|hold| hold.thread == id && hold.activity == Activity::Subagent);
                if (state.owed > 0 || state.agents_running()) && !listed {
                    holds.push(Hold::new(&id, Activity::Subagent));
                }
            }
            holds.extend(
                state
                    .wake
                    .as_ref()
                    .and_then(|pending| of_wake(&id, &pending.wake, now, grace)),
            );
        }
        holds.extend(
            self.terminal_commands()
                .into_iter()
                .map(|(thread, work)| of_work(&thread, &work)),
        );
        if self.inner.update_activities.load(std::sync::atomic::Ordering::SeqCst) != 0 {
            holds.push(Hold {
                title: "Updating".into(),
                ..Hold::new("", Activity::Turn)
            });
        }
        let mut titles = std::collections::HashMap::new();
        for hold in holds.iter_mut().filter(|hold| !hold.thread.is_empty()) {
            hold.session = titles
                .entry(hold.thread.clone())
                .or_insert_with(|| match self.store().thread(&hold.thread) {
                    Ok(Some(record)) => record.summary.title,
                    _ => String::new(),
                })
                .clone();
        }
        holds
    }
}

#[cfg(test)]
#[path = "awake_tests.rs"]
mod tests;
