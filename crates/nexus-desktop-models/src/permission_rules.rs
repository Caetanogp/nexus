//! The approval card's rules: its answers' words, the line saying where the session runs, the rule "Allow for this
//! session" keeps, which blocks are tool requests, a request's exact payload and folder, and the tray's title. The
//! app's `workspace/permission_queue.rs` draws the card and keeps the queue.

use nexus_workbench::event::{PLAN_TOOL, PermissionSuggestion, QUESTION_TOOL};
use serde_json::Value;

use crate::code_blocks::Block;

/// The card's answers, with the canon's words (`canon_transcript.py`, `parts/approval-card.html`).
pub const ALLOW: &str = "Allow";
pub const ALLOW_SESSION: &str = "Allow for this session";
pub const DENY: &str = "Deny";
/// The rules menu, behind its own quiet link: the canon's proposed "Allow always for a pattern" (TR-X1).
pub const ALLOW_ALWAYS: &str = "Allow always…";
/// Opens the reason sent with Deny.
pub const DENY_WITH_REASON: &str = "Deny with a reason…";

/// Where the session runs, for the card's location line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunsOn {
    Here,
    Cloud,
    /// A server reached over SSH, by its saved name.
    Server(String),
}

/// The card's location line: "On this computer", "On a cloud machine", or the server's name.
pub fn place_line(place: &RunsOn) -> String {
    match place {
        RunsOn::Here => "On this computer".into(),
        RunsOn::Cloud => "On a cloud machine".into(),
        RunsOn::Server(name) => format!("On {name}"),
    }
}

/// The rule "Allow for this session" keeps, as the phone's answer picks it (`session_sync/control/answer.rs`'s
/// `session_rule`): Codex's and Nexus's `acceptForSession`, else a rule the agent already scoped to the session. A rule
/// saved past the session never stands in for it, so with none the button does not show.
pub fn session_suggestion(suggestions: &[PermissionSuggestion]) -> Option<usize> {
    let raw = |ix: usize| &suggestions[ix].raw;
    (0..suggestions.len())
        .find(|&ix| raw(ix).as_str() == Some("acceptForSession"))
        .or_else(|| {
            (0..suggestions.len()).find(|&ix| {
                let raw = raw(ix);
                let field = |key: &str| raw.get(key).and_then(Value::as_str);
                field("destination") == Some("session")
                    && field("behavior") != Some("deny")
                    && match field("type") {
                        Some("setMode") => field("mode") == Some("acceptEdits"),
                        Some("addRules" | "addDirectories") => true,
                        _ => false,
                    }
            })
        })
}

pub fn tool_request(block: &Block) -> Option<&str> {
    match block {
        Block::Approval {
            request_id,
            tool,
            answer: None,
            ..
        } if tool != QUESTION_TOOL && tool != PLAN_TOOL => Some(request_id),
        _ => None,
    }
}

/// Exact command text, including compound and multiline commands. Generic tools retain their full input.
pub fn payload(tool: &str, input: &Value) -> String {
    for key in ["command", "cmd"] {
        if let Some(command) = input.get(key).and_then(Value::as_str) {
            return command.to_string();
        }
    }
    if tool == "exec_command"
        && let Some(command) = input.as_str()
    {
        return command.to_string();
    }
    serde_json::to_string_pretty(input).unwrap_or_else(|_| input.to_string())
}

pub fn directory(input: &Value) -> Option<&str> {
    ["cwd", "workdir", "working_directory"]
        .into_iter()
        .find_map(|key| input.get(key).and_then(Value::as_str))
}

/// The tray's title: "1 command needs permission", "3 requests need permission".
pub fn needs_label(pending: &[&Block]) -> String {
    let count = pending.len();
    let commands = pending.iter().all(|block| {
        matches!(block,
        Block::Approval { input, .. } if input.get("command").is_some() || input.get("cmd").is_some())
    });
    match (commands, count) {
        (true, 1) => "1 command needs permission".into(),
        (true, _) => format!("{count} commands need permission"),
        (false, 1) => "1 request needs permission".into(),
        (false, _) => format!("{count} requests need permission"),
    }
}

/// One "Always allow" rule in plain words (`suggestions.ts`'s `describe`): what it allows, and for how long.
#[derive(Debug, Clone, PartialEq)]
pub struct SuggestionView {
    /// Its index in the request, sent back when picked.
    pub index: usize,
    pub title: String,
    /// The words of the title to show in code type: a command.
    pub code: Option<String>,
    pub scope: &'static str,
}

/// The request's rules, described, with deny rules and repeats left out (`describeAll`): picking a row allows this
/// request, so a deny rule would say the opposite of what it does.
pub fn describe_all(suggestions: &[PermissionSuggestion]) -> Vec<SuggestionView> {
    let mut seen = Vec::new();
    suggestions
        .iter()
        .enumerate()
        .filter(|(_, suggestion)| suggestion.raw.get("behavior").and_then(Value::as_str) != Some("deny"))
        .map(|(index, suggestion)| describe(suggestion, index))
        .filter(|view| {
            let key = (view.title.clone(), view.code.clone(), view.scope);
            let new = !seen.contains(&key);
            seen.push(key);
            new
        })
        .collect()
}

fn describe(suggestion: &PermissionSuggestion, index: usize) -> SuggestionView {
    let raw = &suggestion.raw;
    let scope = match raw.get("destination").and_then(Value::as_str) {
        Some("session") => "For the rest of this session",
        Some("localSettings") => "In this project, from now on, just for you",
        Some("projectSettings") => "In this project, from now on, for everyone",
        Some("userSettings") => "In every project, from now on",
        _ => "From now on",
    };
    let kind = raw.get("type").and_then(Value::as_str).unwrap_or(&suggestion.kind);
    let view = |title: String, code: Option<String>| SuggestionView {
        index,
        title,
        code,
        scope,
    };
    match kind {
        "addRules" | "replaceRules" => {
            let rules = raw.get("rules").and_then(Value::as_array).cloned().unwrap_or_default();
            match rules.as_slice() {
                [rule] => {
                    let (title, code) = rule_view(rule);
                    return view(title, code);
                }
                [_, _, ..] => {
                    let title = rules
                        .iter()
                        .map(|rule| match rule_view(rule) {
                            (title, Some(code)) => format!("{title} {code}"),
                            (title, None) => title,
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    return view(title, None);
                }
                [] => {}
            }
        }
        "setMode" => {
            let title = match raw.get("mode").and_then(Value::as_str) {
                Some("acceptEdits") => "Every file edit".to_string(),
                Some("auto") => "Auto mode".to_string(),
                Some("bypassPermissions") => "Everything, without asking".to_string(),
                Some(mode) => format!("{mode} mode"),
                None => "Another mode".to_string(),
            };
            return view(title, None);
        }
        "addDirectories" => {
            let dirs: Vec<String> = raw
                .get("directories")
                .and_then(Value::as_array)
                .map(|dirs| dirs.iter().filter_map(Value::as_str).map(tidy_home).collect())
                .unwrap_or_default();
            let title = if dirs.is_empty() {
                "Working in another folder".to_string()
            } else {
                format!("Working in {}", dirs.join(", "))
            };
            return view(title, None);
        }
        _ => {}
    }
    SuggestionView {
        index,
        title: suggestion.label.clone(),
        code: None,
        scope: "",
    }
}

/// One rule (`ruleView`): `Commands starting with npm test`, `Reading ~/src`, `Fetching from example.com`.
fn rule_view(rule: &Value) -> (String, Option<String>) {
    let tool = rule.get("toolName").and_then(Value::as_str).unwrap_or("");
    let content = rule.get("ruleContent").and_then(Value::as_str).unwrap_or("").trim();
    match tool {
        "Bash" if content.is_empty() => ("Every command".into(), None),
        "Bash" => match content.strip_suffix(":*") {
            Some(prefix) => ("Commands starting with".into(), Some(prefix.to_string())),
            None => ("The command".into(), Some(content.to_string())),
        },
        "WebFetch" => match content.trim_start_matches("domain:") {
            "" => ("Fetching any page".into(), None),
            domain => (format!("Fetching from {domain}"), None),
        },
        "WebSearch" => ("Searching the web".into(), None),
        "Read" | "Glob" | "Grep" | "LS" | "NotebookRead" => match content {
            "" => ("Reading any file".into(), None),
            path => (format!("Reading {}", tidy_path(path)), None),
        },
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => match content {
            "" => ("Editing any file".into(), None),
            path => (format!("Editing {}", tidy_path(path)), None),
        },
        tool if tool.starts_with("mcp__") => {
            let mut parts = tool.split("__").skip(1);
            let server = parts.next().unwrap_or("");
            match parts.next() {
                Some(name) => (format!("{} on {server}", name.replace('_', " ")), None),
                None => (format!("Every {server} tool"), None),
            }
        }
        tool => {
            let tool = if tool.is_empty() { "tool" } else { tool };
            if content.is_empty() {
                (format!("Every {tool} request"), None)
            } else {
                (format!("{tool} on {content}"), None)
            }
        }
    }
}

/// A path with the home folder as `~` (`tidyHome`).
fn tidy_home(path: &str) -> String {
    for root in ["/Users/", "/home/"] {
        if let Some(rest) = path.strip_prefix(root) {
            return match rest.find('/') {
                Some(slash) => format!("~{}", &rest[slash..]),
                None => "~".into(),
            };
        }
    }
    if path.is_empty() { "/".into() } else { path.into() }
}

/// A path in Claude Code's rule syntax as a person reads it (`tidyPath`): `//abs/**` is absolute, `/rel` is relative.
fn tidy_path(content: &str) -> String {
    let bare = content.trim_end_matches("/**").trim_end_matches("/*");
    if let Some(absolute) = bare.strip_prefix("//") {
        return tidy_home(&format!("/{absolute}"));
    }
    if let Some(relative) = bare.strip_prefix('/') {
        return if relative.is_empty() {
            ".".into()
        } else {
            relative.into()
        };
    }
    if bare.is_empty() { "/".into() } else { bare.into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn allow_for_this_session_keeps_only_a_rule_scoped_to_the_session() {
        let suggestion = |raw: Value| PermissionSuggestion {
            kind: String::new(),
            label: String::new(),
            raw,
        };
        let project = suggestion(
            json!({"type":"addRules","destination":"localSettings","behavior":"allow",
            "rules":[{"toolName":"Bash","ruleContent":"npm test:*"}]}),
        );
        let edits = suggestion(json!({"type":"setMode","mode":"acceptEdits","destination":"session"}));
        let deny = suggestion(json!({"type":"addRules","destination":"session","behavior":"deny"}));
        // A rule saved past the session never stands in: no button.
        assert_eq!(session_suggestion(std::slice::from_ref(&project)), None);
        assert_eq!(session_suggestion(&[project.clone(), deny.clone(), edits]), Some(2));
        assert_eq!(
            session_suggestion(&[deny, project, suggestion(json!("acceptForSession"))]),
            Some(2)
        );
    }

    #[test]
    fn compound_commands_keep_their_full_payload_and_directory() {
        let input = json!({"command":"echo first && echo second\nprintf third","workdir":"/work/other"});
        assert_eq!(payload("Bash", &input), "echo first && echo second\nprintf third");
        assert_eq!(directory(&input), Some("/work/other"));
        assert_eq!(
            payload("Edit", &json!({"new_string":"entire text"})),
            "{\n  \"new_string\": \"entire text\"\n}"
        );
    }

    #[test]
    fn suggestions_read_in_plain_words() {
        let suggestion = |raw: Value| PermissionSuggestion {
            kind: "addRules".into(),
            label: "label".into(),
            raw,
        };
        let views = describe_all(&[
            suggestion(
                serde_json::from_str::<Value>(
                    r#"{ "type": "addRules", "destination": "session",
                        "rules": [{ "toolName": "Bash", "ruleContent": "npm test:*" }] }"#,
                )
                .unwrap(),
            ),
            suggestion(
                serde_json::from_str::<Value>(
                    r#"{ "type": "addRules", "destination": "session",
                        "rules": [{ "toolName": "Bash", "ruleContent": "npm test:*" }] }"#,
                )
                .unwrap(),
            ),
            suggestion(
                serde_json::from_str::<Value>(r#"{ "type": "addRules", "behavior": "deny", "rules": [] }"#).unwrap(),
            ),
            suggestion(
                serde_json::from_str::<Value>(
                    r#"{ "type": "addRules", "destination": "localSettings",
                        "rules": [{ "toolName": "Read", "ruleContent": "//home/ada/src/**" }] }"#,
                )
                .unwrap(),
            ),
        ]);
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].title, "Commands starting with");
        assert_eq!(views[0].code.as_deref(), Some("npm test"));
        assert_eq!(views[0].scope, "For the rest of this session");
        assert_eq!(views[1].index, 3);
        assert_eq!(views[1].title, "Reading ~/src");
    }
}
