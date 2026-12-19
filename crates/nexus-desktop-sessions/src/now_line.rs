//! The now line's words, shared by a session's transcript and a side chat's: what the agent is doing, the latest
//! thought as one line, the step of a session being made, and the seed of the turn's 3D icon. The drawing stays in the
//! app (`code_view.rs`).

use gpui_kit::SharedString;

use crate::code::{self, Block};
use crate::code_folds::hidden_tool;
use crate::code_run::NewSession;

/// What the agent is doing right now, from the last block of its work (`code::work_tail`): a call still waiting on its
/// result reads as its verb and target ("Running", `cargo bench`); a thought, or anything else, as None (the line says
/// "Thinking").
pub fn now_doing(blocks: &[Block]) -> Option<(&'static str, String)> {
    let last = &blocks[code::work_tail(blocks)?];
    let Block::Tool {
        name,
        summary,
        error: None,
        call,
        ..
    } = last
    else {
        return None;
    };
    if call.output.is_some() || hidden_tool(name) {
        return None;
    }
    let verb = match name.as_str() {
        "Bash" | "BashOutput" => "Running",
        "Read" | "NotebookRead" => "Reading",
        "Edit" | "MultiEdit" | "NotebookEdit" => "Editing",
        "Write" => "Writing",
        "Grep" | "Glob" | "LS" | "WebSearch" => "Searching",
        "WebFetch" => "Fetching",
        "Task" | "Agent" => "Starting a sub-agent",
        _ => "Working",
    };
    Some((verb, summary.clone()))
}

/// What the agent is doing as the now line shows it, which picks the line's motion: one before the model starts,
/// another while it generates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Now {
    /// The session is not generating yet (its worktree, its checkout, its machine, its setup script): the live mark
    /// breathes, the line says the step, and a strip of dots runs under it.
    Starting,
    /// The model works: a 3D icon picked for the turn (`motion::solid`), and a live
    /// summary (the call that runs, else the latest thought).
    Generating,
    /// The agent waits on the person: a pause mark, nothing moves.
    Waiting,
}

/// The now line's state and words. `start`: a step before the model starts, in words and an optional target; `doing`:
/// the call still running (from [`now_doing`]: "Running" and `cargo test`); `thought`: the latest thought's summary
/// (from [`thought_summary`]). Starting comes first, then waiting on the person, then the call, then the thought, else
/// "Thinking…".
pub fn now_line(
    start: Option<(String, Option<String>)>,
    waiting: bool,
    doing: Option<(&'static str, String)>,
    thought: Option<String>,
) -> (Now, SharedString, Option<String>) {
    if let Some((words, target)) = start {
        return (Now::Starting, words.into(), target.filter(|target| !target.is_empty()));
    }
    if waiting {
        return (Now::Waiting, "Waiting for you".into(), None);
    }
    match (doing, thought) {
        (Some((verb, target)), _) => (
            Now::Generating,
            verb.into(),
            Some(target).filter(|target| !target.is_empty()),
        ),
        (None, Some(thought)) => (Now::Generating, thought.into(), None),
        (None, None) => (Now::Generating, "Thinking…".into(), None),
    }
}

/// What a session that is being made does, as the now line says it, from what it was asked to make: a pull request's
/// checkout, a worktree and its base, a cloud machine, or the session alone.
pub fn start_words(new: &NewSession, cloud: bool) -> String {
    match (new.review, new.worktree, cloud) {
        (Some(number), _, _) => format!("Checking out pull request #{number}…"),
        (None, true, _) => {
            let base = new.base.as_deref().unwrap_or("main");
            format!(
                "Creating a worktree from {}…",
                base.strip_prefix("origin/").unwrap_or(base)
            )
        }
        (None, false, true) => "Starting the cloud machine…".into(),
        (None, false, false) => "Starting the session…".into(),
    }
}

/// What a message on its way to the session waits on, as the now line says it (`wb:send_step`).
pub fn send_step_words(step: &nexus_workbench::send_step::Step) -> String {
    use nexus_workbench::send_step::Step;
    match step {
        Step::Starting => "Waiting for the session to be ready…".into(),
        Step::PlanUsage => "Checking plan usage…".into(),
        Step::Stopping => "Stopping the previous agent…".into(),
        Step::Subsessions { count: 1 } => "Waiting for 1 subsession…".into(),
        Step::Subsessions { count } => format!("Waiting for {count} subsessions…"),
    }
}

/// The command of the setup script still running at the end of the session's work, if one is.
pub fn setup_running(blocks: &[Block]) -> Option<String> {
    blocks.iter().rev().find_map(|block| match block {
        Block::Setup(row) if row.status == nexus_workbench::event::SetupStatus::Running => Some(row.command.clone()),
        _ => None,
    })
}

/// How long a summary may be, in characters, before it is cut at a word.
const SUMMARY: usize = 64;

/// The latest thought of the turn under way, as one line: its first sentence, without Markdown's marks,
/// cut at a word to 64 characters, with one ellipsis. None before the turn's first thought.
pub fn thought_summary(blocks: &[Block]) -> Option<String> {
    let text = blocks.iter().rev().find_map(|block| match block {
        Block::User { from: None, .. } => Some(None),
        Block::Thinking(text, _) => Some(Some(text.as_str())),
        _ => None,
    })??;
    let plain: String = text.chars().filter(|c| !matches!(c, '*' | '`' | '#' | '_')).collect();
    let first = plain
        .split(['\n', '.', '?', '!', ':'])
        .map(str::trim)
        .find(|sentence| !sentence.is_empty())?;
    let line = if first.chars().count() > SUMMARY {
        let cut: String = first.chars().take(SUMMARY).collect();
        cut.rsplit_once(' ').map_or(cut.clone(), |(head, _)| head.to_string())
    } else {
        first.to_string()
    };
    Some(format!("{}…", line.trim_end_matches([',', ';', ' '])))
}

/// A turn's identity, to pick its 3D icon: the session (`id`) and the person's latest message in it. The icon holds
/// for the turn, and the next message draws a new one.
pub fn turn_seed(id: &str, blocks: &[Block]) -> u64 {
    use std::hash::{Hash, Hasher};
    let message = blocks.iter().rev().find_map(|block| match block {
        Block::User { seq, from: None, .. } => Some(*seq),
        _ => None,
    });
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (id, message).hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests;
