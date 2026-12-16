//! Codex's computer use, as T3 Code shows it. The ChatGPT app's `computer-use@openai-bundled` plugin drives Mac and
//! Windows apps through a JavaScript REPL server (`cua_repl`, or `node_repl` running `@oai/sky`). Codex reports each
//! step as an `mcpToolCall`, with `codex/toolSurface` `{"kind":"computerUse"}` in its result's `_meta`. It asks for
//! access to each app with an MCP elicitation (`mcpServer/elicitation/request`), whose form offers once, this session
//! or always. Nexus turns nothing on: the plugin loads from the person's own `~/.codex` when they installed it.
//! Shapes from `openai/codex`'s `turn_metadata_extractors/mcp_tests.rs` and T3 Code's `CodexMcpElicitation.test.ts`.

use serde_json::{Map, Value, json};

use crate::event::PermissionSuggestion;

/// The server part of a computer-use call's tool name, so its row reads "Computer Use · <what it does>".
pub(crate) const SERVER: &str = "computer_use";

/// The tool name of a computer-use call (`mcp__computer_use__<step>`), or None when the item is another MCP call.
/// `<step>` is the title the plugin gives the step, else the app it drives, else "control apps".
pub(crate) fn tool_name(item: &Value) -> Option<String> {
    if !is_computer_use(item) {
        return None;
    }
    let arguments = item.get("arguments");
    let field = |key: &str| {
        arguments
            .and_then(|arguments| arguments.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(String::from)
    };
    let step = field("title")
        .or_else(|| app(item).map(|app| format!("use {app}")))
        .or_else(|| field("appName"))
        .unwrap_or_else(|| "control apps".into());
    let step: String = step
        .chars()
        .map(|c| if c.is_whitespace() || c == '_' { '_' } else { c })
        .collect();
    Some(format!("mcp__{SERVER}__{step}"))
}

/// A call is computer use when Codex says so in its result, or, before it ends, when it runs on the computer-use REPL
/// or imports the plugin's `@oai/sky` library (T3 Code's `dynamicToolSurface`).
fn is_computer_use(item: &Value) -> bool {
    if item
        .pointer("/result/_meta/codex~1toolSurface/kind")
        .and_then(Value::as_str)
        == Some("computerUse")
    {
        return true;
    }
    let server = item.get("server").and_then(Value::as_str).unwrap_or_default();
    let code = item
        .pointer("/arguments/code")
        .and_then(Value::as_str)
        .unwrap_or_default();
    server == "cua_repl" || (server == "node_repl" && (code.contains("@oai/sky") || uses_sky(code)))
}

/// `sky.` as a name of its own (`sky.click(...)`), not the end of another (`whisky.`).
fn uses_sky(code: &str) -> bool {
    code.match_indices("sky").any(|(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + 3..].trim_start();
        !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$') && after.starts_with('.')
    })
}

/// The app a finished call drove, by the name the surface gives it.
fn app(item: &Value) -> Option<String> {
    let app = item.pointer("/result/_meta/codex~1toolSurface/app")?;
    let name = match app.get("kind").and_then(Value::as_str)? {
        "displayName" => app.get("displayName")?.as_str()?.to_string(),
        // `com.apple.Safari` reads as Safari.
        "appId" => app.get("appId")?.as_str()?.rsplit('.').next()?.to_string(),
        _ => return None,
    };
    Some(name).filter(|name| !name.trim().is_empty())
}

/// An MCP server's request for input that the approval card can answer: its title, its words and its "remember"
/// buttons. None when the card cannot answer it (a URL to open, a field to fill), so Codex is told "cancel".
pub(crate) struct Ask {
    /// The tool name the card shows: `mcp__<server>__<app>`, so it reads "use Computer Use · Safari".
    pub tool: String,
    pub message: String,
    pub suggestions: Vec<PermissionSuggestion>,
}

/// The decision an answer carries: once, for this session, or always.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Accept {
    Once,
    Session,
    Always,
}

impl Accept {
    fn kind(self) -> &'static str {
        match self {
            Accept::Once => "accept",
            Accept::Session => "acceptForSession",
            Accept::Always => "acceptAlways",
        }
    }

    /// The decision a "remember" button sent back (its `raw`), or Once.
    pub(crate) fn from_raw(raw: Option<&Value>) -> Accept {
        match raw.and_then(Value::as_str) {
            Some("acceptForSession") => Accept::Session,
            Some("acceptAlways") => Accept::Always,
            _ => Accept::Once,
        }
    }
}

pub(crate) fn ask(params: &Value) -> Option<Ask> {
    if !matches!(mode(params), "form" | "openai/form") || accept(params, Accept::Once).is_none() {
        return None;
    }
    let server = text(params.get("serverName"));
    let message = text(params.get("message"));
    let app = app_name(params).unwrap_or_else(|| server.clone());
    let mut labels: Vec<(Accept, String)> = Vec::new();
    let meta = params.get("_meta");
    let persist: Vec<&str> = match meta.and_then(|meta| meta.get("persist")) {
        Some(Value::String(one)) => vec![one.as_str()],
        Some(Value::Array(many)) => many.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    };
    for value in persist {
        if let Some(scope) = persistence(value) {
            labels.push((scope, String::new()));
        }
    }
    for (value, title) in options(params) {
        if let Some(scope) = persistence(&value) {
            labels.retain(|(seen, _)| *seen != scope);
            labels.push((scope, title.unwrap_or_default()));
        }
    }
    let properties = params.pointer("/requestedSchema/properties").and_then(Value::as_object);
    for (key, field) in properties.into_iter().flatten() {
        if field.get("type").and_then(Value::as_str) == Some("boolean")
            && is_persistence_field(key, field)
            && !labels.iter().any(|(seen, _)| *seen == Accept::Always)
        {
            let title = field.get("title").and_then(Value::as_str).unwrap_or_default();
            labels.push((Accept::Always, title.to_string()));
        }
    }
    let mut suggestions = Vec::new();
    for scope in [Accept::Session, Accept::Always] {
        let Some((_, label)) = labels.iter().find(|(seen, _)| *seen == scope) else {
            continue;
        };
        if accept(params, scope).is_none() {
            continue;
        }
        let label = match (label.trim(), scope) {
            ("", Accept::Session) => format!("Allow {app} for this session"),
            ("", _) => format!("Always allow {app}"),
            (label, _) => label.to_string(),
        };
        suggestions.push(PermissionSuggestion {
            kind: scope.kind().into(),
            label,
            raw: json!(scope.kind()),
        });
    }
    Some(Ask {
        tool: format!("mcp__{server}__{}", app.replace(char::is_whitespace, "_")),
        message,
        suggestions,
    })
}

/// The answer to an accepted request: each field set to its once/session/always option, or its default. None when
/// a required field stays empty.
pub(crate) fn accept(params: &Value, scope: Accept) -> Option<Value> {
    let schema = params.get("requestedSchema");
    let mut content = Map::new();
    let properties = schema
        .and_then(|schema| schema.get("properties"))
        .and_then(Value::as_object);
    for (key, field) in properties.into_iter().flatten() {
        let chosen = field_options(field).into_iter().find(|(value, _)| match scope {
            Accept::Once => persistence(value).is_none() && is_once(value),
            scope => persistence(value) == Some(scope),
        });
        if let Some((value, _)) = chosen {
            content.insert(key.clone(), Value::String(value));
        } else if field.get("type").and_then(Value::as_str) == Some("boolean") && is_persistence_field(key, field) {
            content.insert(key.clone(), Value::Bool(scope == Accept::Always));
        } else if let Some(default) = field.get("default").filter(|default| !default.is_null()) {
            content.insert(key.clone(), default.clone());
        }
    }
    let required = schema
        .and_then(|schema| schema.get("required"))
        .and_then(Value::as_array);
    if required
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|key| !content.contains_key(key))
    {
        return None;
    }
    let mut response = json!({"action": "accept"});
    if schema.is_some() {
        response["content"] = Value::Object(content);
    }
    match scope {
        Accept::Once => {}
        Accept::Session => response["_meta"] = json!({"persist": "session"}),
        Accept::Always => response["_meta"] = json!({"persist": "always"}),
    }
    Some(response)
}

/// `decline` is the person's refusal, which Codex's plugins may remember; `cancel` leaves nothing saved.
pub(crate) fn refuse(cancel: bool) -> Value {
    json!({"action": if cancel { "cancel" } else { "decline" }})
}

fn mode(params: &Value) -> &str {
    params.get("mode").and_then(Value::as_str).unwrap_or("form")
}

fn text(value: Option<&Value>) -> String {
    value.and_then(Value::as_str).unwrap_or_default().to_string()
}

/// The app the request is about, from the plugin's metadata, else its "Allow ChatGPT to use <app>?" message.
fn app_name(params: &Value) -> Option<String> {
    let meta = params.get("_meta");
    let from = |path: &str| {
        meta.and_then(|meta| meta.pointer(path))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(String::from)
    };
    from("/app_name")
        .or_else(|| from("/appName"))
        .or_else(|| from("/app"))
        .or_else(|| from("/target/app"))
        .or_else(|| from("/target/name"))
        .or_else(|| {
            let message = params.get("message")?.as_str()?;
            let rest = message.strip_prefix("Allow ChatGPT to use ")?;
            Some(rest.strip_suffix('?')?.trim().to_string()).filter(|name| !name.is_empty())
        })
        .or_else(|| from("/connector_name"))
        .or_else(|| from("/connectorName"))
}

/// Every option of every field: (value, title).
fn options(params: &Value) -> Vec<(String, Option<String>)> {
    params
        .pointer("/requestedSchema/properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .flat_map(|(_, field)| field_options(field))
        .collect()
}

/// A field's choices, from `oneOf`/`anyOf` (`const` and `title`) or `enum` (with `enumNames`).
fn field_options(field: &Value) -> Vec<(String, Option<String>)> {
    let titled = ["oneOf", "anyOf"]
        .iter()
        .filter_map(|key| field.get(*key).and_then(Value::as_array))
        .flatten()
        .filter_map(|option| {
            let value = option.get("const")?.as_str()?.to_string();
            let title = option.get("title").and_then(Value::as_str).map(String::from);
            Some((value, title))
        });
    let names = field.get("enumNames").and_then(Value::as_array);
    let listed = field
        .get("enum")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(n, value)| {
            let title = names
                .and_then(|names| names.get(n))
                .and_then(Value::as_str)
                .map(String::from);
            Some((value.as_str()?.to_string(), title))
        });
    titled.chain(listed).collect()
}

fn persistence(value: &str) -> Option<Accept> {
    let value = value.to_lowercase();
    if value.contains("session") {
        Some(Accept::Session)
    } else if ["always", "permanent", "forever", "persistent"]
        .iter()
        .any(|word| value.contains(word))
    {
        Some(Accept::Always)
    } else {
        None
    }
}

/// "once", "accept", "allow once", "approve this time" and the like.
fn is_once(value: &str) -> bool {
    let words: Vec<String> = value
        .to_lowercase()
        .split(|c: char| c == '_' || c == '-' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(String::from)
        .collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    matches!(
        words.as_slice(),
        ["once" | "accept" | "approve" | "allow"]
            | ["accept" | "approve" | "allow", "once"]
            | ["accept" | "approve" | "allow", "once", "only"]
            | ["accept" | "approve" | "allow", "this", "time"]
    )
}

fn is_persistence_field(key: &str, field: &Value) -> bool {
    let said = |value: Option<&str>| value.is_some_and(|value| persistence(value).is_some());
    said(Some(key))
        || said(field.get("title").and_then(Value::as_str))
        || said(field.get("description").and_then(Value::as_str))
}

#[cfg(test)]
#[path = "codex_computer_use_tests.rs"]
mod tests;
