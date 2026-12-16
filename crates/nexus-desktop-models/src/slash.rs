//! The "/" commands' rules (`slashCommands`, `commandSubmission`): Nexus's own commands and the agent's reported ones,
//! the "/" word being typed, what a sent "/" message does, and the commands queued behind a running turn. The menu
//! that lists them and the commands' effects are the app's (`workspace/slash.rs`).

use std::collections::HashSet;

use nexus_workbench::event::SessionAgent;

use crate::mention_text::MentionQuery;

/// What a Nexus command opens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Browser,
    Terminal,
    Status,
    Model,
    Effort,
    Permissions,
    Mcp,
    Help,
    SideChat,
    Compact,
    /// How full the session's context is, as a note under the composer.
    Context,
    /// A fresh conversation: the new session form, on the open session's project, agent and model.
    Clear,
    Restart,
    /// The session's unique name: shown alone, set or cleared with an argument (`Submission::Name`).
    Name,
}

impl Action {
    /// Typed while a turn runs, it waits in the queue (`QueuedCommand`) and runs when the turn ends. Every other
    /// command runs at once: a model or effort picked during a turn applies from the next one.
    pub fn waits_for_turn(self) -> bool {
        match self {
            Action::Compact | Action::Context | Action::Clear => true,
            Action::Browser
            | Action::Terminal
            | Action::Status
            | Action::Model
            | Action::Effort
            | Action::Permissions
            | Action::Mcp
            | Action::Help
            | Action::SideChat
            | Action::Restart
            | Action::Name => false,
        }
    }
}

/// A Nexus command typed during a turn: a row in the composer's "On queue" list until the turn ends, when it runs,
/// or until its X takes it back. It lives with the open session's view, in memory: closing the view or the app
/// drops it, and nothing about it is saved.
#[derive(Clone, Debug, PartialEq)]
pub struct QueuedCommand {
    pub id: u64,
    pub action: Action,
    /// `/compact`'s instructions.
    pub instructions: Option<String>,
}

impl QueuedCommand {
    /// What its queue row reads: the command as typed.
    pub fn line(&self) -> String {
        let name = UI_COMMANDS
            .iter()
            .find(|(action, ..)| *action == self.action)
            .map_or("", |(_, name, _)| name);
        match &self.instructions {
            Some(instructions) => format!("/{name} {instructions}"),
            None => format!("/{name}"),
        }
    }
}

/// The queue's commands with `command` added last, its id one past the largest.
pub fn enqueue(queue: &mut Vec<QueuedCommand>, action: Action, instructions: Option<String>) {
    let id = queue.iter().map(|command| command.id + 1).max().unwrap_or(0);
    queue.push(QueuedCommand {
        id,
        action,
        instructions,
    });
}

pub const COMPACT_UNAVAILABLE: &str = "Resume an agent that supports compaction.";
pub const NATIVE_BUSY: &str = "Send this command when the turn ends.";

/// An open session's rules over its commands: `/compact` runs only where the agent reported compaction. A turn that
/// runs refuses none of `Action::waits_for_turn`'s commands: they queue.
pub fn session_rules(commands: &mut [SlashCommand], compact: bool) {
    for command in commands {
        if command.action == Some(Action::Compact) {
            command.reason = (!compact).then_some(COMPACT_UNAVAILABLE);
        }
    }
}

/// Nexus's own commands (`UI_COMMANDS`), in the Nexus app's order, with its hints.
pub const UI_COMMANDS: [(Action, &str, &str); 16] = [
    (Action::Browser, "browser", "Open this session’s browser"),
    (Action::Terminal, "terminal", "Open a terminal in this session’s folder"),
    (Action::Status, "status", "Show this session’s connection details"),
    (Action::Model, "model", "Open the Nexus model picker"),
    (Action::Effort, "effort", "Open reasoning effort and permissions"),
    (Action::Permissions, "permissions", "Open the Nexus permission mode"),
    (Action::Compact, "compact", "Compact this conversation"),
    (Action::Context, "context", "Show how full this session’s context is"),
    (Action::Clear, "clear", "Start a fresh conversation in a new session"),
    (Action::Restart, "restart", "End the agent; the next message resumes it"),
    (
        Action::Name,
        "name",
        "Name this session so other sessions and the CLI can reach it",
    ),
    (
        Action::Name,
        "rename",
        "Same as /name: name this session so other sessions and the CLI can reach it",
    ),
    (Action::Mcp, "mcp", "Open this computer's MCP settings"),
    (Action::Help, "help", "Show Nexus keyboard shortcuts"),
    (Action::SideChat, "btw", "Ask about this session in a side chat"),
    (Action::SideChat, "side", "Open a side chat"),
];

/// Nexus's commands as the search palette lists them (the Nexus app's palette runs `slashCommands`' controls too).
pub fn palette_commands() -> [(Action, &'static str, &'static str); 16] {
    UI_COMMANDS
}

#[derive(Clone, Debug, PartialEq)]
pub struct SlashCommand {
    pub name: String,
    pub hint: String,
    /// A Nexus command's control; None for the agent's.
    pub action: Option<Action>,
    /// Why it can't run now: the row is dimmed, and picking it says this.
    pub reason: Option<&'static str>,
}

/// The rows for the "/" word `slash` out of `commands`. Inside a message the rows are the agent's commands only, and
/// none is refused: the word goes to the agent as text, not as a command.
pub fn rows_for(slash: &SlashAt, mut commands: Vec<SlashCommand>) -> Vec<SlashCommand> {
    if slash.inline {
        commands.retain(|command| command.action.is_none());
        for command in &mut commands {
            command.reason = None;
        }
    } else {
        // A pick only fills the draft. Submission still checks the original list against the current turn.
        for command in &mut commands {
            if command.reason == Some(NATIVE_BUSY) {
                command.hint = "Send when idle".into();
                command.reason = None;
            }
        }
    }
    match_commands(commands, &slash.at.query)
}

/// The agent's commands that a Nexus command of the same name replaces: the menu lists only Nexus's, with no
/// `agent:` alias. Any other clash keeps the agent's command as `agent:<name>`.
pub const REPLACED: [&str; 2] = ["rename", "compact"];

/// The word typed after a leading "/" (`slashQuery`), lowercase, or None when the text is not a bare slash command in
/// progress: a space, a second line or any other character closes the menu.
pub fn slash_query(text: &str) -> Option<String> {
    let rest = text.strip_prefix('/')?;
    rest.chars().all(command_char).then(|| rest.to_lowercase())
}

pub fn command_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == ':' || c == '-'
}

/// The "/" command being typed at `caret`, in bytes of the composer's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashAt {
    /// The word, from the "/" to the caret; `query` is what follows the "/", lowercase.
    pub at: MentionQuery,
    /// The word is not at the message's start: it goes to the agent as text, so only the agent's commands fit.
    pub inline: bool,
}

/// The "/" command at `caret`, or None. A message that is only "/word" is one wherever the caret is. Elsewhere the
/// word must start the text or follow a space or a line break (so "src/main" opens nothing), and the caret must end it.
pub fn slash_at(text: &str, caret: usize) -> Option<SlashAt> {
    if let Some(query) = slash_query(text) {
        let at = MentionQuery {
            query,
            start: 0,
            end: text.len(),
        };
        return Some(SlashAt { at, inline: false });
    }
    let end = crate::mention_text::clamp(text, caret);
    if text[end..].chars().next().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let start = crate::mention_text::word_start(text, end);
    let rest = text[start..end].strip_prefix('/')?;
    rest.chars().all(command_char).then(|| SlashAt {
        at: MentionQuery {
            query: rest.to_lowercase(),
            start,
            end,
        },
        inline: start > 0,
    })
}

/// The commands for `agent` (`slashCommands`): Nexus's, then the agent's reported ones (only an agent whose harness
/// reads its native commands), each once, renamed `agent:<name>` where it would shadow one of Nexus's.
pub fn slash_commands(agent: SessionAgent, reported: Option<&[String]>, busy: bool) -> Vec<SlashCommand> {
    let harness = nexus_workbench::harness::harness(agent);
    let mut commands: Vec<SlashCommand> = UI_COMMANDS
        .iter()
        .map(|&(action, name, hint)| SlashCommand {
            name: name.into(),
            hint: hint.into(),
            action: Some(action),
            reason: None,
        })
        .collect();
    if harness.session_features().native_commands.is_none() {
        return commands;
    }
    let reserved: HashSet<_> = UI_COMMANDS.iter().map(|(_, name, _)| *name).collect();
    let mut used = HashSet::new();
    for name in reported.unwrap_or_default() {
        let key = name.to_lowercase();
        if name.is_empty()
            || name.starts_with("__")
            || !name.chars().all(command_char)
            || REPLACED.contains(&key.as_str())
            || !used.insert(key.clone())
        {
            continue;
        }
        let mut alias = name.clone();
        if reserved.contains(key.as_str()) {
            alias = format!("agent:{name}");
            while !used.insert(alias.to_lowercase()) {
                alias = format!("agent:{alias}");
            }
        }
        commands.push(SlashCommand {
            name: alias,
            hint: if key == "autocompact" {
                "Set token limit".into()
            } else {
                format!("{} command: /{name}", harness.label())
            },
            action: None,
            reason: busy.then_some(NATIVE_BUSY),
        });
    }
    commands
}

/// The commands with no session yet: /status says to start one, as the Nexus app's `slashCommands`.
pub fn no_session(mut commands: Vec<SlashCommand>) -> Vec<SlashCommand> {
    for command in &mut commands {
        if command.action == Some(Action::Status) {
            command.reason = Some("Start a session first.");
        }
    }
    commands
}

/// Exact matches win Enter, then prefixes, then other matches. Keep discovery order within each group.
pub fn match_commands(commands: Vec<SlashCommand>, query: &str) -> Vec<SlashCommand> {
    if query.is_empty() {
        return commands;
    }
    let (mut exact, mut starts, mut rest) = (Vec::new(), Vec::new(), Vec::new());
    for command in commands {
        let name = command.name.to_lowercase();
        if name == query {
            exact.push(command);
        } else if name.starts_with(query) {
            starts.push(command);
        } else if name.contains(query) {
            rest.push(command);
        }
    }
    exact.extend(starts);
    exact.extend(rest);
    exact
}

/// What a message sent from the composer does (`commandSubmission`), for a Nexus command or a disabled one. Anything
/// else (text, or an agent's command) goes to the agent as typed.
#[derive(Debug, PartialEq)]
pub enum Submission {
    Action(Action),
    Refused(String),
    Compact(String),
    /// `/name <name>`: the session's new name; empty for `/name --clear`.
    Name(String),
    Text,
}

pub fn submission(text: &str, commands: &[SlashCommand]) -> Submission {
    let Some(rest) = text.trim().strip_prefix('/') else {
        return Submission::Text;
    };
    let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let Some(command) = commands.iter().find(|command| command.name.eq_ignore_ascii_case(name)) else {
        return Submission::Text;
    };
    if let Some(reason) = command.reason {
        return Submission::Refused(reason.into());
    }
    match command.action {
        Some(Action::Compact) if !args.trim().is_empty() => Submission::Compact(args.trim().into()),
        Some(Action::Name) if args.trim() == "--clear" => Submission::Name(String::new()),
        Some(Action::Name) if !args.trim().is_empty() => Submission::Name(args.trim().into()),
        Some(_) if !args.trim().is_empty() => Submission::Refused(format!(
            "/{} opens a Nexus control and accepts no arguments.",
            command.name
        )),
        Some(action) => Submission::Action(action),
        None => Submission::Text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_has_one_route_and_autocompact_remains_a_native_command() {
        let names = ["autocompact".into(), "compact".into()];
        let mut commands = slash_commands(SessionAgent::Claude, Some(&names), false);
        session_rules(&mut commands, true);
        assert_eq!(submission("/compact", &commands), Submission::Action(Action::Compact));
        assert_eq!(submission("/autocompact 400k", &commands), Submission::Text);
        let rows = match_commands(commands, "comp");
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            ["compact", "autocompact"]
        );
    }

    #[test]
    fn a_busy_turn_allows_completion_but_keeps_the_native_command_in_the_draft() {
        let names = ["autocompact".into()];
        let busy = slash_commands(SessionAgent::Claude, Some(&names), true);
        let rows = rows_for(&slash_at("/autocom", 8).unwrap(), busy.clone());
        assert_eq!(rows[0].name, "autocompact");
        assert!(rows[0].reason.is_none());
        assert!(matches!(submission("/autocompact 400k", &busy), Submission::Refused(_)));
        let idle = slash_commands(SessionAgent::Claude, Some(&names), false);
        assert_eq!(submission("/autocompact 400k", &idle), Submission::Text);
    }

    #[test]
    fn an_exact_skill_precedes_longer_prefix_matches() {
        let names = ["review-all".into(), "review".into()];
        let rows = match_commands(slash_commands(SessionAgent::Claude, Some(&names), false), "review");
        assert_eq!(rows[0].name, "review");
    }
}
