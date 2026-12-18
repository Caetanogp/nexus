//! Commands an agent leaves running when its turn ends.
//!
//! An agent often starts a server, a watcher or a slow check, takes what it needed, and replies, while the command
//! runs on in the session's Terminal tab, holding a port and the CPU. A turn that ends with such a command running
//! gets one Nexus notice that names it. That is the stop-hook check other agent harnesses run at the end of a turn.
//! The agent then stops each one it no longer needs (`terminal_stop`) or says why it keeps it.
//!
//! A command is named only when the agent wrote it, still controls it, and did not say it outlives the turn: a
//! watched command (`watch`) already wakes the agent when it exits, and `keep_running` marks one the person needs,
//! such as a dev server they asked for. A sub-agent's command is skipped while the sub-agent runs. A later notice can
//! name the command and its sub-agent after the sub-agent ends. Each command is named at most once.

use super::{Terminals, watch::notice_name};
use crate::event::{LeftoverCommand, LeftoverNotice, NoticeKind, TaskStatus};
use crate::steered_notices::NoticeKind as Steered;
use crate::{Live, Workbench, agents::TaskBook};

#[cfg(test)]
#[path = "leftover_tests.rs"]
pub(super) mod tests;

/// How many commands the notice names. The rest are counted.
const NAMED: usize = 5;

/// Who started a named command, when it was a sub-agent.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Subagent {
    /// The task book has this sub-agent's title.
    Named(String),
    /// The command has a parent the task book does not know.
    Unknown,
}

/// One command the agent left running: its id and the name it may see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Leftover {
    pub(crate) id: String,
    pub(crate) name: String,
    subagent: Option<Subagent>,
}

impl Terminals {
    /// Session `thread`'s commands the agent left running that no reminder named yet, oldest first. Each one
    /// returned is marked, so it is never returned again.
    pub(crate) fn take_leftovers(&self, scope: &str, thread: &str, book: &TaskBook) -> Vec<Leftover> {
        let registry = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let mut leftovers: Vec<(i64, Leftover)> = registry
            .entries
            .iter()
            .filter(|entry| entry.scope == scope && entry.thread == thread)
            .filter_map(|entry| {
                let mut state = entry.state();
                let info = &state.info;
                let left = info.runs()
                    && info.agent_written
                    && info.owner == "agent"
                    && !info.private
                    && !state.watch.requested
                    && !state.keep_running
                    && !state.reminded;
                if !left {
                    return None;
                }
                let subagent = match info.parent_agent_id.as_deref() {
                    None => None,
                    Some(parent) => match book.subagent(parent) {
                        Some((TaskStatus::Running, _)) => return None,
                        Some((TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Stopped, title)) => {
                            let title = notice_name(title);
                            Some(Subagent::Named(if title.is_empty() {
                                notice_name(parent)
                            } else {
                                title
                            }))
                        }
                        None => Some(Subagent::Unknown),
                    },
                };
                state.reminded = true;
                let info = &state.info;
                Some((
                    info.started_at.unwrap_or(info.created_at),
                    Leftover {
                        id: info.id.clone(),
                        name: notice_name(&info.name),
                        subagent,
                    },
                ))
            })
            .collect();
        leftovers.sort_by_key(|(at, _)| *at);
        leftovers.into_iter().map(|(_, leftover)| leftover).collect()
    }
}

/// What the notice says between who started the commands and their names.
const STILL_RUNNING: &str = " still running after your turn ended: ";
/// What ends the notice, after which commands to stop.
const STOP_OR_TELL: &str = " with terminal_stop. Keep one running only when the person needs it, such as a server they \
     asked for, and tell them.";

/// The notice the agent gets: the commands by name and id, and what to do. Never their output. Its row carries
/// [`notice`] as its kind, so the app draws it as steps without reading these words.
pub(crate) fn format_notice(leftovers: &[Leftover]) -> String {
    let mut named: Vec<String> = leftovers
        .iter()
        .take(NAMED)
        .map(|leftover| {
            let command = match leftover.name.as_str() {
                "" => leftover.id.clone(),
                name => format!("\"{name}\" ({})", leftover.id),
            };
            match &leftover.subagent {
                None => command,
                Some(Subagent::Unknown) => format!("{command}, started by a sub-agent"),
                Some(Subagent::Named(subagent)) => format!("{command}, started by sub-agent \"{subagent}\""),
            }
        })
        .collect();
    if leftovers.len() > NAMED {
        named.push(format!("{} more", leftovers.len() - NAMED));
    }
    let attributed = leftovers.iter().any(|leftover| leftover.subagent.is_some());
    let (these, it) = match (leftovers.len() == 1, attributed) {
        (true, false) => ("This command you started is", "it if you no longer need it"),
        (false, false) => ("These commands you started are", "each one you no longer need"),
        (true, true) => ("This command is", "it if you no longer need it"),
        (false, true) => ("These commands are", "each one you no longer need"),
    };
    format!("{these}{STILL_RUNNING}{}. Stop {it}{STOP_OR_TELL}", named.join(", "))
}

/// What [`format_notice`]'s row says, for the app to draw as steps: the commands it names, and how many more it counts.
pub(crate) fn notice(leftovers: &[Leftover]) -> LeftoverNotice {
    LeftoverNotice {
        commands: leftovers
            .iter()
            .take(NAMED)
            .map(|leftover| LeftoverCommand {
                id: leftover.id.clone(),
                name: leftover.name.clone(),
                subagent: leftover.subagent.as_ref().map(|subagent| match subagent {
                    Subagent::Named(title) => title.clone(),
                    Subagent::Unknown => String::new(),
                }),
            })
            .collect(),
        more: leftovers.len().saturating_sub(NAMED),
    }
}

impl Workbench {
    /// The session's turn ended and no other turn follows: tell its agent of the commands it left running, once each.
    /// Not after the person stopped the turn or it failed: then the person decides, not a notice.
    pub(crate) fn remind_leftover_commands(&self, thread_id: &str, live: &Live) {
        if live.state().steered_notices.holds() {
            return;
        }
        let leftovers = self
            .inner
            .terminals
            .take_leftovers(&live.scope, thread_id, &live.state().book);
        if leftovers.is_empty() {
            return;
        }
        let row = NoticeKind::LeftRunning(notice(&leftovers));
        let sent = self.deliver_notice(thread_id, &format_notice(&leftovers), Steered::Other, Some(row));
        if let Err(error) = sent {
            eprintln!("nexus-workbench: {thread_id}: the reminder of commands left running was not sent: {error}");
        }
    }
}
