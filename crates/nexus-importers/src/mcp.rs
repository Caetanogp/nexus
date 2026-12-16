//! MCP servers from Claude Code's and Cursor's JSON (`mcpServers`) and Codex's TOML (`[mcp_servers.<name>]`).
//!
//! Values are never copied. An `env` or `headers` entry keeps only its name, which becomes one of the server's
//! secrets in Nexus, with no value. An argument or a URL query that looks like a key is left out, and the row says so.

use serde_json::Value;

/// A server as Settings › MCP servers keeps it (`nexus_workbench::mcp_servers::McpServer`), without values.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct McpDraft {
    /// Letters, digits, `-` and `_`.
    pub name: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    /// The names of a local server's environment variables or a remote server's headers. Their values stay behind.
    pub secrets: Vec<String>,
}

/// What came of reading one server: the draft and what the import changed. None when it has neither a command nor
/// a URL.
pub type Read = Option<(McpDraft, Vec<String>)>;

/// A server's name in Nexus's alphabet: other characters become `-`.
pub fn server_name(raw: &str) -> Option<String> {
    let name: String = raw
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let name = name.trim_matches('-').to_string();
    (!name.is_empty()).then_some(name)
}

/// The servers in a JSON file's `mcpServers` object, in the file's order.
pub fn from_json(value: &Value) -> Vec<(String, McpDraft, Vec<String>)> {
    let Some(servers) = value.get("mcpServers").and_then(Value::as_object) else {
        return Vec::new();
    };
    servers
        .iter()
        .filter_map(|(raw, entry)| {
            let name = server_name(raw)?;
            let (draft, notes) = json_server(&name, entry)?;
            Some((raw.clone(), draft, notes))
        })
        .collect()
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

fn keys(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_object)
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default()
}

fn json_server(name: &str, entry: &Value) -> Read {
    if let Some(kind) = entry.get("type") {
        crate::mcp_preview::transport(
            Some(kind.as_str()?),
            entry.get("command").is_some(),
            entry.get("url").is_some(),
        )
        .ok()?;
    }
    let command = entry.get("command").and_then(Value::as_str).map(str::to_string);
    let url = entry.get("url").and_then(Value::as_str).map(str::to_string);
    let mut secrets = keys(entry.get("env"));
    secrets.extend(keys(entry.get("headers")));
    finish(name, command, strings(entry.get("args")), url, secrets, Vec::new())
}

/// The servers in Codex's `config.toml`, in name order.
pub fn from_toml(text: &str) -> Vec<(String, McpDraft, Vec<String>)> {
    let Ok(table) = text.parse::<toml::Table>() else {
        return Vec::new();
    };
    let Some(servers) = table.get("mcp_servers").and_then(toml::Value::as_table) else {
        return Vec::new();
    };
    servers
        .iter()
        .filter_map(|(raw, entry)| {
            let name = server_name(raw)?;
            let entry = entry.as_table()?;
            if let Some(kind) = entry.get("type") {
                crate::mcp_preview::transport(
                    Some(kind.as_str()?),
                    entry.contains_key("command"),
                    entry.contains_key("url"),
                )
                .ok()?;
            }
            let text = |key: &str| entry.get(key).and_then(toml::Value::as_str).map(str::to_string);
            let table_keys = |key: &str| -> Vec<String> {
                entry
                    .get(key)
                    .and_then(toml::Value::as_table)
                    .map(|t| t.keys().cloned().collect())
                    .unwrap_or_default()
            };
            let args = entry
                .get("args")
                .and_then(toml::Value::as_array)
                .map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let mut secrets = table_keys("env");
            secrets.extend(table_keys("http_headers"));
            secrets.extend(table_keys("env_http_headers"));
            let mut notes = Vec::new();
            if let Some(var) = text("bearer_token_env_var") {
                secrets.push("Authorization".into());
                notes.push(format!(
                    "Codex read its token from {var}: give Authorization the value Bearer <token>."
                ));
            }
            let (draft, more) = finish(&name, text("command"), args, text("url"), secrets, notes)?;
            Some((raw.clone(), draft, more))
        })
        .collect()
}

pub(crate) fn finish(
    name: &str,
    command: Option<String>,
    args: Vec<String>,
    url: Option<String>,
    mut secrets: Vec<String>,
    mut notes: Vec<String>,
) -> Read {
    let (command, url) = match (
        command.filter(|c| !c.trim().is_empty()),
        url.filter(|u| !u.trim().is_empty()),
    ) {
        (Some(command), _) => (Some(command), None),
        (None, Some(url)) => (None, Some(url)),
        (None, None) => return None,
    };
    let (args, dropped) = scrub_args(args);
    if dropped > 0 {
        notes.push(format!(
            "Left out {dropped} argument{} that looked like a key. Add it back in Settings › MCP servers.",
            if dropped == 1 { "" } else { "s" }
        ));
    }
    let url = url.map(|url| {
        let (kept, stripped) = scrub_url(&url);
        if stripped {
            notes.push("Left out the address's query, which looked like it held a key.".into());
        }
        kept
    });
    secrets.retain(|secret| !secret.trim().is_empty());
    secrets.dedup();
    if !secrets.is_empty() {
        notes.push(format!("Needs a value for {} after import.", secrets.join(", ")));
    }
    Some((
        McpDraft {
            name: name.to_string(),
            command,
            args,
            url,
            secrets,
        },
        notes,
    ))
}

/// A flag whose next argument is a secret: `--token`, `--api-key`, `--password`…
fn secret_flag(arg: &str) -> bool {
    let flag = arg.trim_start_matches('-').to_ascii_lowercase();
    arg.starts_with('-')
        && !arg.contains('=')
        && ["token", "key", "secret", "password", "auth"]
            .iter()
            .any(|word| flag.contains(word))
}

/// Whether an argument looks like a key: a known prefix, `name=value` with a secret's name, or a long run of letters
/// and digits with no path or dot in it.
pub fn looks_secret(arg: &str) -> bool {
    let lower = arg.to_ascii_lowercase();
    const PREFIXES: [&str; 9] = [
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "glpat-",
        "akia",
        "bearer ",
    ];
    if PREFIXES.iter().any(|prefix| lower.starts_with(prefix)) {
        return true;
    }
    if let Some((name, value)) = lower.split_once('=') {
        return !value.is_empty()
            && ["token", "key", "secret", "password", "auth"]
                .iter()
                .any(|word| name.contains(word));
    }
    arg.len() >= 32
        && arg
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        && arg.chars().any(|ch| ch.is_ascii_digit())
        && arg.chars().any(|ch| ch.is_ascii_alphabetic())
}

/// The arguments without the ones that look like keys, and how many were left out.
fn scrub_args(args: Vec<String>) -> (Vec<String>, usize) {
    let mut kept = Vec::with_capacity(args.len());
    let mut dropped = 0;
    let mut after_flag = false;
    for arg in args {
        if after_flag {
            after_flag = false;
            // `--token ${VAR}` refers to a variable, which carries no value.
            if !arg.starts_with('$') {
                kept.pop();
                dropped += 1;
                continue;
            }
        }
        if looks_secret(&arg) {
            dropped += 1;
            continue;
        }
        after_flag = secret_flag(&arg);
        kept.push(arg);
    }
    (kept, dropped)
}

/// The address without its query when the query names a key, and whether it was cut.
fn scrub_url(url: &str) -> (String, bool) {
    match url.split_once('?') {
        Some((base, query)) if query.split('&').any(looks_secret) => (base.to_string(), true),
        _ => (url.to_string(), false),
    }
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;
