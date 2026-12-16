//! `nexus app`: the Nexus app's action catalog from a script or a terminal, as agents in Nexus reach it
//! (`find_app_action`, `do_app_action`). It talks to Nexus for desktop over its outside access, as `nexus sessions`
//! does: same socket, same grant. Nothing goes to Gateway.
//!
//! `find` needs a read grant; `do` needs act, except for an action that only reads. A change shows the person an Undo
//! notice that names the nexus CLI, and prints the token `app.undo` takes.

use serde_json::{Map, Value, json};

use crate::Context;
use crate::error::{CliError, Result, usage};
use crate::json::pretty;
use crate::sessions::{CLIENT, Desktop};
use crate::style::{Style, pad_end};

pub const APP_COMMANDS: &[(&str, &str)] = &[
    (
        "find [<query>] [--json]",
        "The app actions that match the query, all for none: id, tier (read, reversible or confirm) and what it does",
    ),
    (
        "do <id> [<json-args>] [--json]",
        "Run an action with its arguments, a JSON object (- reads stdin). A change shows an Undo notice in Nexus and prints its undo token; an action of tier confirm asks the person first, so do it in Nexus",
    ),
];

const USAGE: &str = "nexus app [find|do]";
const DO_USAGE: &str = "nexus app do <id> [<json-args>]";

pub fn app_help(style: &Style) -> Vec<String> {
    let mut lines = vec![format!("{}  {USAGE}", style.bold("Usage")), String::new()];
    for (usage, text) in APP_COMMANDS {
        lines.push(format!("  {}", style.cyan(usage)));
        lines.push(format!("      {text}"));
    }
    lines.push(String::new());
    lines.push(style.dim("Turn on Outside access in Nexus for desktop first: Settings, MCP servers."));
    lines
}

/// The arguments `do` sends: the JSON object given, `-` for stdin, or none.
fn action_args(ctx: &Context, word: Option<&String>) -> Result<Value> {
    let text = match word.map(String::as_str) {
        None => return Ok(json!({})),
        Some("-") => ctx.io.read_stdin(),
        Some(text) => text.to_string(),
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(value @ Value::Object(_)) => Ok(value),
        _ => usage(
            "The arguments are one JSON object, such as '{\"session_ids\": [\"t_1\"]}'.",
            Some(DO_USAGE),
        ),
    }
}

pub fn app_command(rest: &[String], ctx: &Context, json: bool, style: &Style) -> Result<i32> {
    let out = |line: &str| ctx.io.out(line);
    let print = |value: &Value| {
        ctx.io.out(&pretty(value));
        Ok(0)
    };
    match rest.first().map(String::as_str).unwrap_or("help") {
        "help" => {
            if json {
                return print(&json!({"usage": USAGE, "commands": ["find", "do"]}));
            }
            for line in app_help(style) {
                out(&line);
            }
            Ok(0)
        }
        "find" => {
            let mut arguments = Map::new();
            let query = rest[1..].join(" ");
            if !query.trim().is_empty() {
                arguments.insert("query".into(), json!(query));
            }
            let found = Desktop::new(ctx, CLIENT)?.call("find_app_action", Value::Object(arguments))?;
            if json {
                return print(&found);
            }
            let actions = found["actions"].as_array().cloned().unwrap_or_default();
            if actions.is_empty() {
                out("No app action matches.");
                return Ok(0);
            }
            let width = actions
                .iter()
                .filter_map(|action| action["id"].as_str())
                .map(|id| id.chars().count())
                .max()
                .unwrap_or(0)
                + 2;
            for action in &actions {
                out(&format!(
                    "{}{}{}",
                    style.cyan(&pad_end(action["id"].as_str().unwrap_or_default(), width)),
                    pad_end(action["tier"].as_str().unwrap_or_default(), 12),
                    action["summary"].as_str().unwrap_or_default()
                ));
            }
            Ok(0)
        }
        "do" => {
            let Some(id) = rest.get(1).filter(|id| !id.is_empty()) else {
                return usage("Name the action: its id, from nexus app find.", Some(DO_USAGE));
            };
            if rest.len() > 3 {
                return usage("Give the arguments as one JSON object, in quotes.", Some(DO_USAGE));
            }
            let arguments = json!({"id": id, "args": action_args(ctx, rest.get(2))?});
            let done = Desktop::new(ctx, CLIENT)?.call("do_app_action", arguments)?;
            if json {
                return print(&done);
            }
            match &done["result"] {
                Value::Null => out("Done."),
                result => out(&pretty(result)),
            }
            if let Some(token) = done["undo"].as_str() {
                out(&style.dim(&format!("Undo: nexus app do app.undo '{}'", json!({ "token": token }))));
            }
            Ok(0)
        }
        other => Err(CliError::usage(format!("Unknown command app {other}."), Some(USAGE)).into()),
    }
}
