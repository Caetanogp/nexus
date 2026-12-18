//! The agent's knowledge base about Nexus: what Nexus does today and how, which the agent reads with its
//! `nexus_docs` tool when a question or a task needs it. The system prompt (`prompt.rs`) holds only a map of it,
//! because every step sends the prompt again.
//!
//! - `knowledge/<topic>.md`: the hand-written topics, built into the binary. Each says what one part of Nexus is, the
//!   commands that reach it, its limits and who may use it. A test checks every `nexus` command and flag they show
//!   against the CLI's own catalog (`catalog.rs`), so a renamed command fails here, not in front of a person.
//! - `commands` and `nexus <command>`: made from that catalog when asked, so they are never stale.
//! - `status`: read from Gateway when asked: who the agent acts as, and what this Gateway has on.
//!
//! The tool reads only: it never asks the person, and a subagent has it too.

use serde_json::{Value, json};

use super::prompt::Host;
use super::tools::Action;
use crate::agent_routes::prose_list;
use crate::catalog::{command_catalog, find_command};
use crate::client::Client;
use nexus_client::agent_entries::Agent;

/// The tool that reads the knowledge base.
pub const TOOL: &str = "nexus_docs";

/// The topics made when asked, with what the index says of each.
const STATUS: &str = "status";
const COMMANDS: &str = "commands";
const MADE: [(&str, &str); 3] = [
    (
        STATUS,
        "who you act as now: the organization, the person, their role, and what this Gateway has on (live)",
    ),
    (COMMANDS, "every `nexus` command, one line each"),
    (
        "nexus <command>",
        "one command's usage, flags and examples, such as `nexus pages share`",
    ),
];

/// One hand-written topic: its name, what it covers (for the index), and its text.
struct Topic {
    name: &'static str,
    covers: String,
    text: String,
}

/// The places in a topic's text that the catalog fills, and what fills each. `staff` adds the staff-only text.
fn places(staff: bool) -> [(&'static str, String); 7] {
    use crate::agent_routes::launchers;
    [
        // Every agent's name: `Claude Code, Codex, Antigravity and OpenCode`.
        ("{{agents}}", agent_names(|_| true)),
        // The agents with a Gateway route: `Claude Code and Codex`.
        (
            "{{gateway_agents}}",
            agent_names(|agent| agent.entry().billing.gateway.is_some()),
        ),
        // The agents with no Gateway route.
        (
            "{{plan_agents}}",
            agent_names(|agent| agent.entry().billing.gateway.is_none()),
        ),
        // Each launcher: `` `nexus claude`, `nexus codex`, `nexus agy` ``.
        (
            "{{launchers}}",
            prose_list(
                &launchers()
                    .map(|agent| format!("`nexus {}`", agent.command()))
                    .collect::<Vec<_>>(),
                "and",
            ),
        ),
        // The launchers that write the person's skills into the agent's skills folder: `` `nexus claude`, `nexus codex` ``.
        (
            "{{skills_launchers}}",
            launchers()
                .filter(|agent| agent.entry().profile.skills.is_some())
                .map(|agent| format!("`nexus {}`", agent.command()))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        // The agents a policy applies to, those with a Gateway route: `` `claude`, `codex` ``.
        (
            "{{policy_agents}}",
            crate::models::policy_agents()
                .map(|agent| format!("`{agent}`"))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        // Where errors.md suggests `nexus triage`: only in a build with the staff-only commands.
        ("{{triage}}", triage_paragraph(staff)),
    ]
}

/// The paragraph that suggests `nexus triage` to Nexus's own people; empty in the open-source build (`staff` off).
fn triage_paragraph(staff: bool) -> String {
    if staff {
        "\nWhen the person works at Nexus and the defect is in Nexus itself, suggest `nexus triage`.\n\
         It starts an agent that reads this computer's Nexus logs, diagnoses the defect and drafts a report.\n\
         The person approves the report, then `nexus triage send <file> --yes` posts it to the Nexus team."
            .to_string()
    } else {
        String::new()
    }
}

/// A topic's text with its places filled.
fn filled(text: &str, places: &[(&'static str, String)]) -> String {
    places
        .iter()
        .fold(text.to_string(), |text, (place, value)| text.replace(place, value))
}

/// The text without its `## Grok` sections when this build does not list Grok (nexus-agents' `grok` feature).
fn unlisted_out(text: String) -> String {
    if Agent::ALL.contains(&Agent::Grok) {
        return text;
    }
    let mut skipping = false;
    text.split_inclusive('\n')
        .filter(|line| {
            if line.starts_with("## ") {
                skipping = line.trim_end() == "## Grok";
            }
            !skipping
        })
        .collect()
}

macro_rules! topic {
    ($places:expr, $name:literal, $covers:expr) => {
        Topic {
            name: $name,
            covers: String::from($covers),
            text: unlisted_out(filled(include_str!(concat!("knowledge/", $name, ".md")), $places)),
        }
    };
}

/// The names of the agents `which` keeps, as a person lists them: `Claude Code, Codex, Antigravity and OpenCode`.
fn agent_names(which: impl Fn(&Agent) -> bool) -> String {
    let names: Vec<String> = Agent::ALL
        .into_iter()
        .filter(|agent| which(agent))
        .map(|agent| agent.entry().identity.name.to_string())
        .collect();
    prose_list(&names, "and")
}

/// What the coding-agents topic covers: the agents with a Gateway route, from the catalog.
fn coding_agents_covers() -> String {
    format!(
        "{} through Nexus: their two routes, a run, `nexus agents` and `nexus mcp`",
        agent_names(|agent| agent.entry().billing.gateway.is_some())
    )
}

/// What the plan-agents topic covers: the agents with no Gateway route.
fn plan_agents_covers() -> String {
    format!(
        "{} without Gateway",
        agent_names(|agent| agent.entry().billing.gateway.is_none())
    )
}

/// Every topic, in the order the index lists them, as this build fills them.
fn topics() -> Vec<Topic> {
    topics_for(cfg!(feature = "staff"))
}

/// Every topic, with the staff-only text or without it.
fn topics_for(staff: bool) -> Vec<Topic> {
    let places = places(staff);
    vec![
        topic!(
            &places,
            "overview",
            "what Nexus is, where people use it, and the map of these topics"
        ),
        topic!(
            &places,
            "about-nexus",
            "Nexus the product: what it is, what is open source, its apps, and its site and docs"
        ),
        topic!(
            &places,
            "session",
            "the `nexus` terminal session: its modes, keys and slash commands"
        ),
        topic!(&places, "agent", "you: your tools, approvals, subagents and limits"),
        topic!(
            &places,
            "models",
            "the model catalog, `nexus/auto`, model policies and refusals"
        ),
        topic!(&places, "spend", "budgets, spend limits, usage, and who pays"),
        topic!(&places, "pages", "pages: write, publish, change, share and view one"),
        topic!(&places, "design", "design canvases, design systems and slide decks"),
        topic!(&places, "chat", "chat sessions, and sharing a chat as an artifact"),
        topic!(&places, "coding-agents", coding_agents_covers()),
        topic!(
            &places,
            "shared-memory",
            "local memory for coding agents, including import and export"
        ),
        topic!(&places, "plan-agents", plan_agents_covers()),
        topic!(
            &places,
            "commits",
            "the Nexus co-author line on commits made in Nexus sessions, and how to turn it off"
        ),
        topic!(
            &places,
            "organization",
            "organizations, roles, members, teams and the audit log"
        ),
        topic!(
            &places,
            "auth",
            "sign-in, API keys, provider keys, and commands that hold secrets"
        ),
        topic!(
            &places,
            "connectors",
            "connectors to outside systems such as GitHub, Jira and Linear"
        ),
        topic!(
            &places,
            "skills",
            "skills: a person's SKILL.md files and the organization's library"
        ),
        topic!(
            &places,
            "assistant",
            "the person's own assistant (`@nexus`): its commands, approvals, voice mode, the phone and passwords"
        ),
        topic!(
            &places,
            "slack-and-inbox",
            "Slack and `@nexus` in it, routines (the morning brief) and the notifications inbox"
        ),
        topic!(
            &places,
            "desktop",
            "Nexus for desktop: Code sessions, the side pane and the app's tools"
        ),
        topic!(
            &places,
            "desktop-sessions",
            "Code sessions from a script or another agent: start, stop, archive and hand off"
        ),
        topic!(
            &places,
            "api",
            "the Nexus API, for code that calls Nexus or models through it"
        ),
        topic!(&places, "errors", "error codes and what fixes each"),
    ]
}

/// Other words a model may ask a topic by. A word that is also a command gets the topic, with a line that says how to
/// get the command's usage.
const ALIASES: &[(&str, &str)] = &[
    ("nexus", "overview"),
    ("help", "overview"),
    ("about", "about-nexus"),
    ("open-source", "about-nexus"),
    ("website", "about-nexus"),
    ("pricing", "about-nexus"),
    ("price", "about-nexus"),
    ("prices", "about-nexus"),
    ("phone", "overview"),
    ("mobile", "overview"),
    ("iphone", "overview"),
    ("android", "overview"),
    ("tui", "session"),
    ("terminal", "session"),
    ("shortcuts", "session"),
    ("tools", "agent"),
    ("approvals", "agent"),
    ("subagents", "agent"),
    ("model", "models"),
    ("policy", "models"),
    ("policies", "models"),
    ("budget", "spend"),
    ("budgets", "spend"),
    ("billing", "spend"),
    ("usage", "spend"),
    ("analytics", "spend"),
    ("page", "pages"),
    ("publish", "pages"),
    ("slides", "design"),
    ("deck", "design"),
    ("design-system", "design"),
    ("artifacts", "chat"),
    ("sharing", "chat"),
    ("share", "chat"),
    ("claude", "coding-agents"),
    ("codex", "coding-agents"),
    ("antigravity", "plan-agents"),
    ("agy", "plan-agents"),
    ("opencode", "plan-agents"),
    ("grok", "plan-agents"),
    ("agents", "coding-agents"),
    ("mcp", "coding-agents"),
    ("memory", "shared-memory"),
    ("commit", "commits"),
    ("co-author", "commits"),
    ("trailer", "commits"),
    ("org", "organization"),
    ("orgs", "organization"),
    ("team", "organization"),
    ("teams", "organization"),
    ("roles", "organization"),
    ("members", "organization"),
    ("audit", "organization"),
    ("service-accounts", "organization"),
    ("login", "auth"),
    ("keys", "auth"),
    ("tokens", "auth"),
    ("secrets", "auth"),
    ("connector", "connectors"),
    ("connections", "connectors"),
    ("connect", "connectors"),
    ("skill", "skills"),
    ("slack", "slack-and-inbox"),
    ("routines", "slack-and-inbox"),
    ("notifications", "slack-and-inbox"),
    ("inbox", "slack-and-inbox"),
    ("app", "desktop"),
    ("workbench", "desktop"),
    ("sessions", "desktop-sessions"),
    ("handoff", "desktop-sessions"),
    ("hand-off", "desktop-sessions"),
    ("browser", "desktop"),
    ("recordings", "desktop"),
    ("error", "errors"),
    ("me", STATUS),
    ("whoami", STATUS),
];

/// What the Nexus Assistant does not read: the topics about this CLI agent and its terminal, and `status`, a live
/// Gateway read the Assistant does not have.
const NOT_EXPORTED: [&str; 3] = ["agent", "session", STATUS];

/// The knowledge base as the Nexus Assistant reads it (`tests/fixtures/knowledge.json`, of which the Assistant keeps
/// a pinned copy): every topic but [`NOT_EXPORTED`], filled without the staff-only text since every customer's Assistant reads it, and the aliases to
/// them. The shape is a contract with the TypeScript reader; `knowledge_json_is_fresh` keeps the file equal to it.
#[cfg_attr(not(test), allow(dead_code))]
pub fn export() -> Value {
    let topics: Vec<Value> = topics_for(false)
        .into_iter()
        .filter(|topic| !NOT_EXPORTED.contains(&topic.name))
        .map(|topic| json!({ "name": topic.name, "covers": topic.covers, "text": topic.text }))
        .collect();
    let aliases: serde_json::Map<String, Value> = ALIASES
        .iter()
        .filter(|(_, topic)| !NOT_EXPORTED.contains(topic))
        .map(|(alias, topic)| (alias.to_string(), json!(topic)))
        .collect();
    json!({ "version": 1, "topics": topics, "aliases": aliases })
}

/// The topics' names, for the tool's description and the system prompt's tests.
pub fn topic_names() -> Vec<&'static str> {
    topics().iter().map(|topic| topic.name).collect()
}

/// The tool, as `/v1/chat/completions` takes it.
pub fn spec() -> Value {
    let description = format!(
        "Read Nexus's built-in docs: what Nexus does today, and how. Call it before you answer a question about Nexus \
         or use one of its features. It reads only and never asks the person. Topics: {}; `{STATUS}` (who you act as, \
         live); `{COMMANDS}` (every `nexus` command); and `nexus <command>`, such as `nexus pages share`, for one \
         command's usage, flags and examples. With no topic, it lists the topics.",
        topic_names().join(", ")
    );
    json!({
        "type": "function",
        "function": {
            "name": TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "topic": {
                        "type": "string",
                        "description": "A topic's name, `status`, `commands`, or `nexus <command>`.",
                    },
                },
                "required": [],
            },
        }
    })
}

/// The index: every topic and what it covers.
fn index() -> String {
    let mut lines = vec![
        format!("Nexus docs. Call {TOOL} with one of these topics."),
        String::new(),
    ];
    lines.extend(
        topics()
            .iter()
            .map(|topic| format!("- {}: {}", topic.name, topic.covers)),
    );
    lines.extend(MADE.iter().map(|(name, covers)| format!("- {name}: {covers}")));
    lines.join("\n")
}

/// A topic as a model may write it: lower case, with no quotes or marks around it, and its words one space apart.
fn normal(topic: &str) -> String {
    topic
        .trim()
        .trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | '.' | '?' | ':'))
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// What the tool answers for `topic`: the topic's name as the person sees it, and its text. `status` reads Gateway.
pub fn read(topic: &str, status: &dyn Fn() -> String) -> (String, String) {
    let asked = normal(topic);
    if asked.is_empty() || asked == "index" || asked == "topics" {
        return ("index".into(), index());
    }
    let catalog = command_catalog(crate::VERSION);
    // `nexus pages share`: a command, by its own words.
    if let Some(words) = asked.strip_prefix("nexus ") {
        return command_help(&catalog, words);
    }
    if asked == COMMANDS || asked == "command" {
        return (COMMANDS.into(), commands(&catalog));
    }
    let name = asked.replace([' ', '_'], "-");
    let aliased = ALIASES
        .iter()
        .find(|(alias, _)| *alias == name)
        .map(|(_, topic)| *topic);
    if name == STATUS || aliased == Some(STATUS) {
        return (STATUS.into(), status());
    }
    let topics = topics();
    if let Some(topic) = topics.iter().find(|topic| topic.name == name) {
        return (topic.name.into(), topic.text.clone());
    }
    if let Some(topic) = aliased.and_then(|name| topics.iter().find(|topic| topic.name == name)) {
        // The word may be a command too: say how to get its usage.
        let usage = match find_command(commands_of(&catalog), std::slice::from_ref(&name)) {
            Some(_) => format!("\n\nFor the command's own usage and flags, ask for `nexus {name}`."),
            None => String::new(),
        };
        return (topic.name.into(), format!("{}{usage}", topic.text));
    }
    // A command asked for without `nexus` before it, such as `pages share`.
    let words: Vec<String> = asked.split(' ').map(String::from).collect();
    if find_command(commands_of(&catalog), &words).is_some() {
        return command_help(&catalog, &asked);
    }
    (
        asked.clone(),
        format!("There is no topic named `{asked}`.\n\n{}", index()),
    )
}

/// Run the tool: what to tell the model, and what to show the person.
pub fn run(arguments: &str, status: &dyn Fn() -> String) -> (String, Action) {
    let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
    let asked = args.get("topic").and_then(Value::as_str).unwrap_or("");
    let (topic, text) = read(asked, status);
    (text.clone(), Action::Docs { topic, text })
}

fn commands_of(catalog: &Value) -> &[Value] {
    catalog["commands"].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// `commands`: every command of this CLI with what it does, then the flags and exit codes they share.
fn commands(catalog: &Value) -> String {
    let mut lines = vec![
        format!(
            "Every `nexus` command of this CLI ({}). Ask for `nexus <command>` to get one command's usage, flags \
             and examples.",
            text_of(catalog, "version")
        ),
        String::new(),
    ];
    for command in commands_of(catalog) {
        lines.push(format!(
            "- nexus {}: {}",
            text_of(command, "name"),
            text_of(command, "description")
        ));
    }
    lines.push(String::new());
    lines.push("Flags that every command takes:".into());
    for flag in catalog["globalFlags"].as_array().into_iter().flatten() {
        lines.push(format!("- {}: {}", text_of(flag, "name"), text_of(flag, "description")));
    }
    lines.push(String::new());
    lines.push("Exit codes:".into());
    for code in catalog["exitCodes"].as_array().into_iter().flatten() {
        lines.push(format!(
            "- {}: {}",
            code.get("code").and_then(Value::as_i64).unwrap_or(0),
            text_of(code, "meaning")
        ));
    }
    lines.join("\n")
}

/// `nexus <command>`: the deepest command `words` name, as its own help says it: usage, flags, the other forms, its
/// subcommands and examples. Answers the command's name too. A word that names no built-in command gets the product
/// commands' entry, since a Gateway's modules add their own.
fn command_help(catalog: &Value, words: &str) -> (String, String) {
    let all = commands_of(catalog);
    // Up to the first flag or placeholder: `pages share <id> --org` names `pages share`.
    let path: Vec<String> = words
        .split(' ')
        .take_while(|word| word.chars().next().is_some_and(|first| first.is_ascii_alphanumeric()))
        .map(String::from)
        .collect();
    let Some(command) = find_command(all, &path) else {
        let first = path.first().map(String::as_str).unwrap_or(words);
        let product = all
            .iter()
            .find(|command| text_of(command, "name") == "<product>")
            .map(|command| format!("\n\n{}", render(command)))
            .unwrap_or_default();
        return (
            format!("nexus {first}"),
            format!(
                "`{first}` is not a built-in `nexus` command. Ask for `{COMMANDS}` to list them. A product's commands \
                 come from the modules its Gateway registers: `nexus modules` lists them, and `nexus {first} --help` \
                 shows that product's own.{product}"
            ),
        );
    };
    (format!("nexus {}", text_of(command, "name")), render(command))
}

/// One command of the catalog as text.
fn render(command: &Value) -> String {
    let mut lines = vec![
        text_of(command, "usage").to_string(),
        text_of(command, "description").to_string(),
    ];
    let list = |key: &str| command[key].as_array().cloned().unwrap_or_default();
    let variants = list("variants");
    if !variants.is_empty() {
        lines.push(String::new());
        lines.push("The same command also takes these forms:".into());
        for variant in &variants {
            let about = text_of(variant, "description");
            let about = if about.is_empty() {
                String::new()
            } else {
                format!(": {about}")
            };
            lines.push(format!("- {}{about}", text_of(variant, "usage")));
        }
    }
    let flags = list("flags");
    if !flags.is_empty() {
        lines.push(String::new());
        lines.push("Flags:".into());
        for flag in &flags {
            let value = text_of(flag, "value");
            let value = if value.is_empty() {
                String::new()
            } else {
                format!(" {value}")
            };
            lines.push(format!(
                "- {}{value}: {}",
                text_of(flag, "name"),
                text_of(flag, "description")
            ));
        }
    }
    let subcommands = list("subcommands");
    if !subcommands.is_empty() {
        lines.push(String::new());
        lines.push("Subcommands:".into());
        for subcommand in &subcommands {
            lines.push(format!(
                "- {}: {}",
                text_of(subcommand, "usage"),
                text_of(subcommand, "description")
            ));
        }
    }
    let examples = list("examples");
    if !examples.is_empty() {
        lines.push(String::new());
        lines.push("Examples:".into());
        lines.extend(
            examples
                .iter()
                .filter_map(Value::as_str)
                .map(|example| format!("- {example}")),
        );
    }
    lines.join("\n")
}

/// `status`: who the agent acts as, from `GET /v1/tenants/me`, and what this Gateway has on. What Gateway did not say
/// is left out; when it does not answer, the text says so and keeps what this computer knows.
pub fn status(client: &Client, url: &str, host: Host) -> String {
    let mut lines = Vec::new();
    match client.get("/v1/tenants/me") {
        Ok(me) => {
            lines.push("Who you act as, read from Gateway just now:".to_string());
            let part = |pointer: &str| {
                me.pointer(pointer)
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                    .map(String::from)
            };
            let organization = match (part("/tenant/slug"), part("/tenant/name")) {
                (Some(slug), Some(name)) if slug != name => Some(format!("{slug} ({name})")),
                (slug, name) => slug.or(name),
            };
            if let Some(organization) = organization {
                let kind = part("/tenant/kind")
                    .map(|kind| format!(", a {kind} organization"))
                    .unwrap_or_default();
                lines.push(format!("- Organization: {organization}{kind}"));
            }
            if let Some(person) = part("/user/email").or_else(|| part("/user/id")) {
                lines.push(format!("- Person: {person}"));
            }
            if let Some(role) = part("/role") {
                lines.push(format!("- Role: {role}"));
            }
            if let Some(team) = part("/team/slug") {
                lines.push(format!("- Default team: {team}"));
            }
        }
        Err(error) => {
            lines.push(format!(
                "Gateway did not say who you act as (GET /v1/tenants/me): {}",
                crate::error::to_cli_error(&error, url).message
            ));
            lines.push("Run `nexus auth status` to see the CLI's sign-in.".into());
        }
    }
    lines.push(format!("- Gateway: {url}"));
    lines.push(format!("- CLI: nexus {}", crate::VERSION));
    lines.push(format!(
        "- You run in: {}",
        match host {
            Host::Terminal => "the `nexus` terminal session, in agent mode",
            Host::Desktop => "a Code session of Nexus for desktop",
            Host::Program => "another program, with no screen of your own",
        }
    ));
    lines.push(
        "More: `nexus models` lists the models this person may use, `nexus spend` what is left of the budget, and \
         `nexus modules` the products this Gateway registers."
            .into(),
    );
    lines.join("\n")
}

#[cfg(test)]
#[path = "knowledge_tests.rs"]
mod tests;
