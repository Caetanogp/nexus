//! The "/" commands' rules (`slashCommands`, `commandSubmission`): Nexus's own commands and the agent's reported ones,
//! the "/" word being typed, what a sent "/" message does, and the commands queued behind a running turn. The menu
//! that lists them and the commands' effects are the app's (`workspace/slash.rs`).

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

/// An open session's rules over its commands: `/compact` runs only where the agent reported compaction. A turn that
/// runs refuses none of `Action::waits_for_turn`'s commands: they queue.
pub fn session_rules(commands: &mut [SlashCommand], compact: bool) {
    for command in commands {
        if command.action == Some(Action::Compact) && !compact {
            command.reason = Some("This process or host has not reported compaction support. Resume the agent first.");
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
    /// The text the harness accepts, including its invocation prefix.
    pub invocation: Option<String>,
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
    }
    match_commands(commands, &slash.at.query)
}

/// The agent's commands that a Nexus command of the same name replaces: the menu lists only Nexus's, with no
/// `agent:` alias. Any other clash keeps the agent's command as `agent:<name>`.
pub const REPLACED: [&str; 1] = ["rename"];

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
    commands_with_skills(agent, reported, &[], busy)
}

pub fn commands_with_skills(
    agent: SessionAgent,
    reported: Option<&[String]>,
    skills: &[String],
    busy: bool,
) -> Vec<SlashCommand> {
    use nexus_workbench::harness::{SkillProbe, harness};
    let harness = harness(agent);
    let features = harness.session_features();
    let mut commands: Vec<SlashCommand> = UI_COMMANDS
        .iter()
        .map(|&(action, name, hint)| SlashCommand {
            name: name.into(),
            hint: hint.into(),
            action: Some(action),
            invocation: None,
            reason: None,
        })
        .collect();
    let native = features.native_commands.and(reported).unwrap_or_default();
    let skills = features.skill_probe.map(|_| skills).unwrap_or_default();
    let mut used: std::collections::HashSet<_> = commands.iter().map(|command| command.name.to_lowercase()).collect();
    let mut seen = std::collections::HashSet::new();
    for (name, prefix) in native.iter().map(|name| (name, '/')).chain(skills.iter().map(|name| {
        let prefix = if features.skill_probe == Some(SkillProbe::Codex) {
            '$'
        } else {
            '/'
        };
        (name, prefix)
    })) {
        let key = name.to_lowercase();
        if name.is_empty()
            || name.starts_with("__")
            || !name.chars().all(command_char)
            || REPLACED.contains(&key.as_str())
            || !seen.insert(key)
        {
            continue;
        }
        let mut alias = name.clone();
        while !used.insert(alias.to_lowercase()) {
            alias = format!("agent:{alias}");
        }
        commands.push(SlashCommand {
            name: alias,
            hint: format!("{} {prefix}{name}", harness.label()),
            action: None,
            invocation: Some(format!("{prefix}{name}")),
            reason: (busy && agent == SessionAgent::Claude)
                .then_some("Wait for the current turn before running a Claude Code command."),
        });
    }
    commands
}

/// An MCP server's prompt as Claude Code names it, `mcp__<server>__<prompt>`: its server and prompt. The row keeps the
/// full name, which is what the harness runs; the menu shows the prompt, with its server as the hint.
pub fn mcp_prompt(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix("mcp__")?
        .split_once("__")
        .filter(|(server, prompt)| !server.is_empty() && !prompt.is_empty())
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

/// The commands whose names hold `query` (`matchCommands`): those that start with it first, then the rest.
pub fn match_commands(commands: Vec<SlashCommand>, query: &str) -> Vec<SlashCommand> {
    let (starts, rest): (Vec<_>, Vec<_>) = commands
        .into_iter()
        .filter(|command| command.name.to_lowercase().contains(query))
        .partition(|command| command.name.to_lowercase().starts_with(query));
    starts.into_iter().chain(rest).collect()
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

/// The command the harness gets after Nexus has handled its own commands. Keep arguments and whitespace intact.
pub fn native_prompt(text: String, commands: &[SlashCommand]) -> String {
    let Some(rest) = text.strip_prefix('/') else {
        return text;
    };
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let Some(token) = commands
        .iter()
        .find(|command| command.name.eq_ignore_ascii_case(&rest[..end]))
        .and_then(|command| command.invocation.as_deref())
    else {
        return text;
    };
    format!("{token}{}", &rest[end..])
}

#[cfg(test)]
mod skill_tests {
    use super::*;

    #[test]
    fn mcp_prompts_split_into_server_and_prompt_and_run_by_their_full_name() {
        assert_eq!(mcp_prompt("mcp__fixture__summarize"), Some(("fixture", "summarize")));
        assert_eq!(mcp_prompt("mcp__my_server__a__b"), Some(("my_server", "a__b")));
        assert_eq!(mcp_prompt("mcp____x"), None);
        assert_eq!(mcp_prompt("compact"), None);
        let reported = ["compact", "mcp__fixture__summarize"].map(str::to_owned);
        let rows = commands_with_skills(SessionAgent::Claude, Some(&reported), &[], false);
        // Typing the server finds its prompts too, and the harness gets the name it reported.
        assert_eq!(
            match_commands(rows.clone(), "fixture")[0].name,
            "mcp__fixture__summarize"
        );
        assert_eq!(
            native_prompt("/mcp__fixture__summarize  a.txt".into(), &rows),
            "/mcp__fixture__summarize  a.txt"
        );
    }

    #[test]
    fn inventory_matches_prefixes_and_sends_codex_skill_markers_with_arguments() {
        let skills = ["shepherd-prs", "fix-ci", "fix-review"].map(str::to_owned);
        let rows = commands_with_skills(SessionAgent::Codex, None, &skills, false);
        assert_eq!(match_commands(rows.clone(), "shep")[0].name, "shepherd-prs");
        assert_eq!(match_commands(rows.clone(), "fix").len(), 2);
        assert_eq!(
            native_prompt("/shepherd-prs  args".into(), &rows),
            "$shepherd-prs  args"
        );
    }

    #[test]
    fn native_commands_win_duplicates_and_nexus_collisions_keep_their_alias() {
        let commands = ["fixture", "model", "agent:model", "rename"].map(str::to_owned);
        let inventory = ["Fixture", "MODEL", "another", "__private"].map(str::to_owned);
        let rows = commands_with_skills(SessionAgent::Claude, Some(&commands), &inventory, false);
        assert_eq!(
            rows.iter()
                .filter(|row| row.action.is_none())
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["fixture", "agent:model", "agent:agent:model", "another"]
        );
        assert_eq!(submission("/model", &rows), Submission::Action(Action::Model));
        assert_eq!(native_prompt("/agent:model fixture".into(), &rows), "/model fixture");
        assert_eq!(native_prompt("/fixture hello".into(), &rows), "/fixture hello");
    }

    #[test]
    fn an_unsupported_harness_keeps_nexus_controls_without_adopting_other_inventories() {
        let found = ["fixture".to_string()];
        let rows = commands_with_skills(SessionAgent::Nexus, Some(&found), &found, false);
        assert!(match_commands(rows.clone(), "fixture").is_empty());
        assert_eq!(submission("/model", &rows), Submission::Action(Action::Model));
        assert_eq!(native_prompt("/fixture".into(), &rows), "/fixture");
    }
}
