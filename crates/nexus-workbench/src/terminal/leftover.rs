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
use crate::{Live, Workbench, agents::TaskBook, event::TaskStatus};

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

/// The notice the agent gets: the commands by name and id, and what to do. Never their output. [`leftover_notice`]
/// reads it back.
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

/// The notice of commands left running, read back from the transcript's `Notice` row, so the app can draw it as steps
/// and not as the sentence the agent reads. History keeps only the text, so the app reads it here, beside the function
/// that writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftoverNotice {
    /// The commands the notice names, at least one.
    pub commands: Vec<LeftoverCommand>,
    /// How many more it only counts.
    pub more: usize,
}

impl LeftoverNotice {
    /// The first command's id. Each command is named at most once, so it tells one notice from another.
    pub fn key(&self) -> &str {
        self.commands.first().map_or("", |command| command.id.as_str())
    }
}

/// One command of a [`LeftoverNotice`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftoverCommand {
    /// The command's execution id.
    pub id: String,
    /// The name the agent saw, cleaned by [`notice_name`]; empty when it had none.
    pub name: String,
    /// The sub-agent that started it; empty when the notice does not name it.
    pub subagent: Option<String>,
}

/// Reads a notice written by [`format_notice`]; None for any other text.
pub fn leftover_notice(text: &str) -> Option<LeftoverNotice> {
    let (who, rest) = text.trim().split_once(STILL_RUNNING)?;
    if !matches!(
        who,
        "This command you started is" | "These commands you started are" | "This command is" | "These commands are"
    ) {
        return None;
    }
    let (mut rest, _) = rest.strip_suffix(STOP_OR_TELL)?.rsplit_once(". Stop ")?;
    let mut notice = LeftoverNotice {
        commands: Vec::new(),
        more: 0,
    };
    loop {
        if let Some(more) = rest.strip_suffix(" more").and_then(|count| count.parse().ok()) {
            notice.more = more;
            break;
        }
        let (name, id, after) = named_command(rest)?;
        let (subagent, after) = if let Some(quoted) = after.strip_prefix(", started by sub-agent \"") {
            let (title, after) = quoted.split_once('"')?;
            (Some(title.to_string()), after)
        } else if let Some(after) = after.strip_prefix(", started by a sub-agent") {
            (Some(String::new()), after)
        } else {
            (None, after)
        };
        notice.commands.push(LeftoverCommand {
            id: id.to_string(),
            name: name.to_string(),
            subagent,
        });
        if after.is_empty() {
            break;
        }
        rest = after.strip_prefix(", ")?;
    }
    (!notice.commands.is_empty()).then_some(notice)
}

/// Reads a command as the notices write one, `"name" (id)` or its bare id: its name, its id, and the text after it. A
/// name never holds a double quote ([`notice_name`]), so the first one after it closes it.
pub(super) fn named_command(text: &str) -> Option<(&str, &str, &str)> {
    let (name, id, after) = match text.strip_prefix('"') {
        Some(quoted) => {
            let (name, rest) = quoted.split_once("\" (")?;
            let (id, after) = rest.split_once(')')?;
            (name, id, after)
        }
        None => {
            let end = text.find([',', ' ']).unwrap_or(text.len());
            ("", &text[..end], &text[end..])
        }
    };
    (!id.is_empty() && !id.contains(char::is_whitespace)).then_some((name, id, after))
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
        if let Err(error) = self.steer_notice(thread_id, &format_notice(&leftovers)) {
            eprintln!("nexus-workbench: {thread_id}: the reminder of commands left running was not sent: {error}");
        }
    }
}
