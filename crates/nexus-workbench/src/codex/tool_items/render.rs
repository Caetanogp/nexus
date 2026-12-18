use serde_json::{Value, json};

use super::{super::text, ToolKind};
use crate::codex_computer_use;

impl ToolKind {
    pub(in crate::codex) fn image_content(self, item: &Value) -> Option<&Value> {
        match self {
            Self::Mcp => item.pointer("/result/content"),
            Self::Dynamic => item.get("contentItems"),
            Self::Command | Self::FileChange | Self::WebSearch => None,
        }
    }

    /// An item's tool calls as Claude Code's tools: (id, name, input). A file change is one call per file, the first under
    /// the item's id.
    pub(in crate::codex) fn calls(self, item: &Value) -> Vec<(String, String, Value)> {
        let id = text(item.get("id"));
        match self {
            Self::Command => vec![(id, "Bash".into(), json!({"command": command(item)}))],
            Self::FileChange => item
                .get("changes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(n, change)| {
                    let id = if n == 0 { id.clone() } else { format!("{id}:{n}") };
                    let (name, input) = file_change(change);
                    (id, name, input)
                })
                .collect(),
            Self::Mcp => vec![(
                id,
                codex_computer_use::tool_name(item)
                    .unwrap_or_else(|| format!("mcp__{}__{}", text(item.get("server")), text(item.get("tool")))),
                item.get("arguments").cloned().unwrap_or(Value::Null),
            )],
            Self::Dynamic => vec![(
                id,
                text(item.get("tool")),
                item.get("arguments").cloned().unwrap_or(Value::Null),
            )],
            Self::WebSearch => vec![(id, "WebSearch".into(), json!({"query": text(item.get("query"))}))],
        }
    }

    /// What a finished item gave back, and whether it failed.
    pub(in crate::codex) fn outcome(self, item: &Value) -> (String, bool) {
        let status = text(item.get("status"));
        let declined = status == "declined";
        let failed = declined || status == "failed";
        let output = match self {
            Self::Command => {
                let exit = item.get("exitCode").and_then(Value::as_i64);
                let output = text(item.get("aggregatedOutput"));
                return (
                    if declined { "Declined.".into() } else { output },
                    failed || exit.is_some_and(|code| code != 0),
                );
            }
            Self::Mcp => match item.pointer("/error/message").and_then(Value::as_str) {
                Some(error) => return (error.to_string(), true),
                None => blocks(self.image_content(item)),
            },
            Self::Dynamic => {
                let output = blocks(self.image_content(item));
                return (output, failed || item.get("success") == Some(&Value::Bool(false)));
            }
            Self::FileChange | Self::WebSearch => String::new(),
        };
        if declined {
            ("Declined.".into(), true)
        } else if failed {
            ("The change was not applied.".into(), true)
        } else {
            (output, false)
        }
    }
}

/// The command as typed: Codex's own reading of it when it is one command, else the line it runs.
fn command(item: &Value) -> String {
    match item.get("commandActions").and_then(Value::as_array).map(Vec::as_slice) {
        Some([action]) if action.get("command").and_then(Value::as_str).is_some() => text(action.get("command")),
        _ => text(item.get("command")),
    }
}

/// One file of a change: a new file is `Write` with its content; a changed or deleted one is `Edit`, with the lines
/// its diff takes out and puts in.
fn file_change(change: &Value) -> (String, Value) {
    let path = text(change.get("path"));
    let diff = text(change.get("diff"));
    match change.pointer("/kind/type").and_then(Value::as_str) {
        Some("add") => ("Write".into(), json!({"file_path": path, "content": diff})),
        Some("delete") => (
            "Edit".into(),
            json!({"file_path": path, "old_string": diff, "new_string": ""}),
        ),
        _ => {
            let path = change
                .pointer("/kind/move_path")
                .and_then(Value::as_str)
                .map_or(path, String::from);
            let (mut before, mut after) = (Vec::new(), Vec::new());
            // Later: hunks are joined, so lines between two hunks don't show; parse @@ ranges if that misleads.
            for line in diff.lines() {
                if line.starts_with("@@") || line.starts_with('\\') {
                    continue;
                }
                // By prefix, never by byte: a line may start with a multi-byte character, and slicing it would panic.
                if let Some(rest) = line.strip_prefix('-') {
                    before.push(rest);
                } else if let Some(rest) = line.strip_prefix('+') {
                    after.push(rest);
                } else {
                    let rest = line.strip_prefix(' ').unwrap_or(line);
                    before.push(rest);
                    after.push(rest);
                }
            }
            (
                "Edit".into(),
                json!({"file_path": path, "old_string": before.join("\n"), "new_string": after.join("\n")}),
            )
        }
    }
}

/// The text of a list of content blocks.
fn blocks(content: Option<&Value>) -> String {
    content
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;
