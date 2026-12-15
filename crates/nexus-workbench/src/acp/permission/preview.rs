use std::collections::HashSet;

use serde_json::Map;

use super::{Value, field};

type Field = (&'static str, fn(&Value) -> bool);

const FIELDS: &[Field] = &[
    ("kind", tool_kind),
    ("title", Value::is_string),
    ("name", Value::is_string),
    ("rawInput", |_| true),
    ("content", |value| {
        value.as_array().is_some_and(|items| items.iter().all(tool_content))
    }),
    ("locations", |value| {
        value.as_array().is_some_and(|items| items.iter().all(location))
    }),
];

/// The latest validated preview, fixed for the lifetime of an outstanding request.
#[derive(Default)]
pub(in crate::acp) struct ToolSnapshot {
    fields: Map<String, Value>,
    disputed: HashSet<&'static str>,
    permission_closed: bool,
}

pub(in crate::acp) enum ToolUpdate {
    Accepted,
    CancelApproval,
    Refused,
}

impl ToolSnapshot {
    pub(super) fn apply_ask(&mut self, frame: &Value, pending: bool, eligible: bool) -> bool {
        let status_valid = self.observe_status(frame);
        if status_valid && !self.permission_closed && eligible && valid_preview(frame) {
            let fits = self.disputed.is_empty() && !self.changed(frame, pending);
            let replacement = !pending && !self.disputed.is_empty() && self.complete_replacement(frame);
            if fits || replacement {
                self.record(frame);
                return true;
            }
        }
        self.invalidate(frame);
        false
    }

    pub(super) fn apply_update(&mut self, frame: &Value, pending: bool) -> ToolUpdate {
        if !self.observe_status(frame) || !valid_preview(frame) {
            self.invalidate(frame);
            return ToolUpdate::Refused;
        }
        let cancel = pending && (self.permission_closed || self.changed(frame, true));
        self.record(frame);
        if cancel {
            ToolUpdate::CancelApproval
        } else {
            ToolUpdate::Accepted
        }
    }

    pub(in crate::acp) fn approval_input(&self) -> Value {
        // Keep raw input nested so command previews cannot hide the other fields.
        Value::Object(self.fields.clone())
    }

    fn observe_status(&mut self, frame: &Value) -> bool {
        let Some(status) = frame.get("status") else {
            return true;
        };
        match status.as_str() {
            Some("pending") => true,
            Some("in_progress" | "completed" | "failed") => {
                self.permission_closed = true;
                true
            }
            _ => {
                self.permission_closed = true;
                false
            }
        }
    }

    fn changed(&self, frame: &Value, pending: bool) -> bool {
        FIELDS.iter().any(|&(key, _)| {
            let Some(value) = provided(frame, key) else {
                return false;
            };
            let previous = self.fields.get(key);
            (pending || previous.is_some()) && previous != material(value)
        })
    }

    /// A refusal keeps the obligations from every changed or newly disclosed field.
    fn invalidate(&mut self, frame: &Value) {
        for &(key, valid) in FIELDS {
            let Some(value) = provided(frame, key) else { continue };
            if !valid(value) || self.fields.get(key) != material(value) {
                self.fields.remove(key);
                self.disputed.insert(key);
            }
        }
    }

    fn complete_replacement(&self, frame: &Value) -> bool {
        self.fields
            .keys()
            .map(String::as_str)
            .chain(self.disputed.iter().copied())
            .all(|key| frame.get(key).and_then(material).is_some())
    }

    fn record(&mut self, frame: &Value) {
        for &(key, _) in FIELDS {
            let Some(value) = provided(frame, key) else { continue };
            if let Some(value) = material(value) {
                self.fields.insert(key.into(), value.clone());
                self.disputed.remove(key);
            } else {
                self.fields.remove(key);
            }
        }
    }
}

fn provided<'a>(frame: &'a Value, key: &str) -> Option<&'a Value> {
    frame.get(key).filter(|value| !value.is_null())
}

fn material(value: &Value) -> Option<&Value> {
    (!value.is_null() && !value.as_array().is_some_and(Vec::is_empty) && !value.as_object().is_some_and(Map::is_empty))
        .then_some(value)
}

fn valid_preview(frame: &Value) -> bool {
    FIELDS
        .iter()
        .all(|&(key, valid)| provided(frame, key).is_none_or(valid))
}

fn tool_kind(value: &Value) -> bool {
    matches!(
        value.as_str(),
        Some("read" | "edit" | "delete" | "move" | "search" | "execute" | "think" | "fetch" | "switch_mode" | "other")
    )
}

fn location(value: &Value) -> bool {
    nonempty_string(value, "path")
        && provided(value, "line").is_none_or(|line| line.as_u64().is_some_and(|line| u32::try_from(line).is_ok()))
}

fn tool_content(value: &Value) -> bool {
    match field(value, "type") {
        Some("diff") => {
            nonempty_string(value, "path") && strings(value, &["newText"]) && optional_strings(value, &["oldText"])
        }
        Some("content") => content_block(&value["content"]),
        Some("terminal") => nonempty_string(value, "terminalId"),
        Some("session") => nonempty_string(value, "sessionId"),
        _ => false,
    }
}

fn content_block(value: &Value) -> bool {
    match field(value, "type") {
        Some("text") => strings(value, &["text"]),
        Some("image") => strings(value, &["data", "mimeType"]) && optional_strings(value, &["uri"]),
        Some("audio") => strings(value, &["data", "mimeType"]),
        Some("resource") => {
            let resource = &value["resource"];
            strings(resource, &["uri"])
                && optional_strings(resource, &["mimeType", "text", "blob"])
                && (field(resource, "text").is_some() ^ field(resource, "blob").is_some())
        }
        Some("resource_link") => {
            strings(value, &["uri", "name"])
                && optional_strings(value, &["mimeType", "title", "description"])
                && provided(value, "size").is_none_or(|size| size.as_u64().is_some())
        }
        _ => false,
    }
}

fn strings(value: &Value, keys: &[&str]) -> bool {
    keys.iter().all(|key| field(value, key).is_some())
}

fn optional_strings(value: &Value, keys: &[&str]) -> bool {
    keys.iter().all(|key| provided(value, key).is_none_or(Value::is_string))
}

fn nonempty_string(value: &Value, key: &str) -> bool {
    field(value, key).is_some_and(|text| !text.trim().is_empty())
}
