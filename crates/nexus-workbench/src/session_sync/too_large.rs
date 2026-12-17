//! A small event in place of one too large to send. The Gateway upload and the device link both send it, at the
//! event's own number, so the thread never stops at a large event and the phone sees that something was left out.
//!
//! It keeps the event's `kind`, `id`, `parent` and the few fields the timeline needs to place it: a tool result still
//! closes its tool call, and a turn's end still ends the turn. `omittedBytes` is the original size, the name Gateway's
//! cloud history gives an event it holds without its body. A kind the timeline cannot draw this way becomes a
//! `notice`, which every viewer shows.

use serde_json::{Map, Value, json};

/// A thread's events after `?2`, at most `?4`, with bodies of at most `?3` bytes. Each row is `seq`, `at`, the body
/// (null when larger), its size, and for a larger body only its fields as [`placeholder`] reads them: SQLite reads
/// them, so the large body is never loaded here.
pub(crate) const EVENTS_SQL: &str = "select seq, at,
    case when length(cast(body as blob)) <= ?3 then body end,
    length(cast(body as blob)),
    case when length(cast(body as blob)) > ?3 and json_valid(body) then json_object(
      'kind', json_extract(body, '$.kind'), 'id', json_extract(body, '$.id'),
      'parent', json_extract(body, '$.parent'), 'name', json_extract(body, '$.name'),
      'isError', json_extract(body, '$.isError'), 'status', json_extract(body, '$.status'),
      'turnId', json_extract(body, '$.turnId')) end
    from events where thread_id = ?1 and seq > ?2 order by seq limit ?4";

/// One row of [`EVENTS_SQL`] as the body to send: its own, or the placeholder.
pub(crate) fn row_body(row: &rusqlite::Row<'_>) -> rusqlite::Result<String> {
    if let Some(body) = row.get::<_, Option<String>>(2)? {
        return Ok(body);
    }
    let bytes = row.get::<_, i64>(3)?;
    let head = row
        .get::<_, Option<String>>(4)?
        .and_then(|head| serde_json::from_str::<Value>(&head).ok());
    Ok(placeholder(head.as_ref(), usize::try_from(bytes).unwrap_or(0)))
}

/// Kept text fields longer than this are left out: the placeholder stays small.
const FIELD_MAX: usize = 1024;

/// The placeholder for an event of `bytes` bytes whose fields are `head` (the event itself, or [`HEAD_SQL`]'s
/// object). None or anything but an object gives a plain notice.
pub(crate) fn placeholder(head: Option<&Value>, bytes: usize) -> String {
    let text = format!("Too large to show here ({} KiB).", bytes.div_ceil(1024));
    let field = |name: &str| {
        head.and_then(|head| head.get(name))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty() && value.len() <= FIELD_MAX)
            .map(|value| Value::String(value.to_string()))
    };
    let mut out = Map::new();
    let keep = |name: &str, out: &mut Map<String, Value>| {
        if let Some(value) = field(name) {
            out.insert(name.into(), value);
        }
    };
    let kind = field("kind");
    match kind.as_ref().and_then(Value::as_str) {
        Some("toolResult") if field("id").is_some() => {
            out.insert("kind".into(), json!("toolResult"));
            keep("id", &mut out);
            keep("parent", &mut out);
            out.insert("output".into(), json!(text));
            // `json_extract` reads JSON's true as 1.
            let error = head.and_then(|head| head.get("isError"));
            let error = error
                .and_then(Value::as_bool)
                .or(error.and_then(Value::as_i64).map(|n| n != 0));
            out.insert("isError".into(), json!(error.unwrap_or(false)));
            out.insert("truncated".into(), json!(true));
        }
        Some("tool") if field("id").is_some() && field("name").is_some() => {
            out.insert("kind".into(), json!("tool"));
            keep("id", &mut out);
            keep("name", &mut out);
            keep("parent", &mut out);
            out.insert("input".into(), json!({}));
        }
        Some("turnEnd") => {
            out.insert("kind".into(), json!("turnEnd"));
            keep("turnId", &mut out);
            keep("status", &mut out);
            // A turn's end is large only for its error text.
            if field("status").is_some_and(|status| status == "error") {
                out.insert("error".into(), json!(text));
            }
        }
        Some(kind @ ("text" | "thinking" | "user" | "notice" | "error")) => {
            out.insert("kind".into(), json!(kind));
            keep("id", &mut out);
            keep("parent", &mut out);
            out.insert("text".into(), json!(text));
        }
        _ => {
            out.insert("kind".into(), json!("notice"));
            out.insert("text".into(), json!(text));
        }
    }
    out.insert("omittedBytes".into(), json!(bytes));
    Value::Object(out).to_string()
}

/// [`placeholder`] for a body already read.
pub(crate) fn placeholder_of(body: &str) -> String {
    placeholder(serde_json::from_str::<Value>(body).ok().as_ref(), body.len())
}

#[cfg(test)]
#[path = "too_large_tests.rs"]
mod tests;
