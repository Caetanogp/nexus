//! Extract a reason from one output pipe. Codex can prefix a pretty-printed OAuth response
//! with "Error logging in: ...". Never send its raw JSON fields to the card.

use serde_json::Value;

pub(super) fn reason(value: &Value) -> Option<String> {
    message(value).and_then(sentence)
}

fn message(value: &Value) -> Option<&str> {
    match value {
        Value::Array(items) => items.iter().find_map(message),
        Value::Object(fields) => {
            let text = |key: &str| {
                fields
                    .get(key)
                    .and_then(Value::as_str)
                    .filter(|text| !text.trim().is_empty())
            };
            fields
                .get("error")
                .and_then(message)
                .or_else(|| text("error_description"))
                .or_else(|| text("message"))
                .or_else(|| text("detail"))
                .or_else(|| text("error"))
                .or_else(|| text("code"))
        }
        _ => None,
    }
}

/// Keep one short sentence. Do not echo URLs, credentials or stray JSON fragments.
pub(crate) fn sentence(line: &str) -> Option<String> {
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text = line.as_str();
    for prefix in [
        "Error logging in: ",
        "OAuth callback error: ",
        "Sign-in failed: ",
        "Token exchange failed: ",
        "Token exchange error: ",
    ] {
        text = text.strip_prefix(prefix).unwrap_or(text);
    }
    if text.starts_with("token endpoint returned status ")
        && let Some((_, reason)) = text.split_once(": ")
    {
        text = reason;
    }
    let text = text.split(" (request id:").next()?.split(". ").next()?.trim();
    let text = match text {
        "invalid_grant" => "The sign-in code is invalid or has expired",
        "access_denied" => "Sign-in was cancelled",
        _ => text,
    };
    let lower = text.to_ascii_lowercase();
    if !text.contains(char::is_alphanumeric)
        || text.starts_with(['"', '{', '['])
        || [
            "https://",
            "http://",
            "bearer ",
            "access_token",
            "refresh_token",
            "id_token",
            "api_key=",
            "code=",
            "sk-",
            "state=",
            "token=",
            "token:",
            "authorization:",
            "password=",
        ]
        .iter()
        .any(|part| lower.contains(part))
        || text.split_whitespace().any(|word| word.len() > 48 && word.is_ascii())
    {
        return None;
    }
    let mut short: String = text.chars().take(159).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    Some(short)
}
