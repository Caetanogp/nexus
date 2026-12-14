use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use aho_corasick::AhoCorasick;
use serde_json::Value;

use super::MIN_SECRET_CHARS;

const MARKER: &str = "[redacted]";

#[derive(Default)]
pub(super) struct SecretSet {
    values: HashSet<String>,
    redactor: Redactor,
    socket_bytes: usize,
}

impl SecretSet {
    pub(super) fn remember<'a>(&mut self, values: impl IntoIterator<Item = &'a str>) {
        let mut changed = false;
        for value in values {
            if value.chars().take(MIN_SECRET_CHARS).count() == MIN_SECRET_CHARS && !self.values.contains(value) {
                self.values.insert(value.to_owned());
                changed = true;
            }
        }
        if changed {
            self.redactor = match AhoCorasick::new(&self.values) {
                Ok(matcher) => Redactor::Ready(Arc::new(matcher)),
                Err(_) => Redactor::Unavailable,
            };
        }
    }

    pub(super) fn remember_socket_token(&mut self, token: &str, max_bytes: usize) -> bool {
        if self.values.contains(token) {
            return true;
        }
        if token.len() > max_bytes.saturating_sub(self.socket_bytes) {
            return false;
        }
        self.socket_bytes += token.len();
        self.remember([token]);
        true
    }

    pub(super) fn snapshot(&self) -> Redactor {
        self.redactor.clone()
    }
}

#[derive(Clone, Default)]
pub(crate) enum Redactor {
    #[default]
    Empty,
    Ready(Arc<AhoCorasick>),
    Unavailable,
}

pub(crate) struct Unavailable;

pub(crate) const UNAVAILABLE: &str = "Secret redaction is unavailable.";

impl Redactor {
    pub(crate) fn text(&self, text: &str) -> Option<String> {
        let Self::Ready(matcher) = self else { return None };
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        // Matches arrive in end order. Merge overlaps so the longest match is covered in full.
        for found in matcher.find_overlapping_iter(text) {
            let mut start = found.start();
            while let Some(&(previous_start, previous_end)) = ranges.last() {
                if previous_end <= start {
                    break;
                }
                ranges.pop();
                start = start.min(previous_start);
            }
            ranges.push((start, found.end()));
        }
        if ranges.is_empty() {
            return None;
        }
        let mut redacted = String::with_capacity(text.len());
        let mut end = 0;
        for (start, next) in ranges {
            redacted.push_str(&text[end..start]);
            redacted.push_str(MARKER);
            end = next;
        }
        redacted.push_str(&text[end..]);
        Some(redacted)
    }

    fn json(&self, value: &mut Value, parse_text_json: bool) -> bool {
        match value {
            Value::String(text) => self.redact_string(text, parse_text_json),
            Value::Array(items) => {
                let mut changed = false;
                for item in items {
                    changed |= self.json(item, parse_text_json);
                }
                changed
            }
            Value::Object(fields) => {
                let mut renamed = Vec::new();
                let mut changed = false;
                for (name, item) in fields.iter_mut() {
                    changed |= self.json(item, parse_text_json);
                    if let Some(redacted) = self.text(name) {
                        renamed.push((name.clone(), redacted));
                    }
                }
                for (name, redacted) in renamed {
                    let index = fields.keys().position(|key| key == &name);
                    if let Some(index) = index
                        && let Some(item) = fields.shift_remove(&name)
                        && !fields.contains_key(&redacted)
                    {
                        fields.shift_insert(index, redacted, item);
                    }
                    changed = true;
                }
                changed
            }
            _ => false,
        }
    }

    fn redact_string(&self, text: &mut String, parse_text_json: bool) -> bool {
        // Some tools return a JSON object or array as their text output.
        if parse_text_json
            && text.trim_start().starts_with(['{', '['])
            && let Ok(mut output) = serde_json::from_str(text)
            && self.json(&mut output, false)
        {
            // Serializing the redacted JSON drops formatting and keeps content and key order.
            let output = output.to_string();
            *text = self.text(&output).unwrap_or(output);
            true
        } else if let Some(redacted) = self.text(text) {
            *text = redacted;
            true
        } else {
            false
        }
    }

    pub(crate) fn content(&self, text: &mut String) -> Result<(), Unavailable> {
        self.require_available()?;
        self.redact_string(text, true);
        Ok(())
    }

    pub(crate) fn json_content(&self, value: &mut Value) -> Result<(), Unavailable> {
        self.require_available()?;
        self.json(value, true);
        Ok(())
    }

    pub(crate) fn require_available(&self) -> Result<(), Unavailable> {
        match self {
            Self::Unavailable => Err(Unavailable),
            _ => Ok(()),
        }
    }

    pub(crate) fn same_snapshot(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Empty, Self::Empty) => true,
            (Self::Ready(left), Self::Ready(right)) => Arc::ptr_eq(left, right),
            _ => false,
        }
    }

    pub(crate) fn body<'a>(&self, body: &'a str) -> Option<Cow<'a, str>> {
        match self {
            Self::Empty => return Some(Cow::Borrowed(body)),
            Self::Unavailable => return None,
            Self::Ready(_) => {}
        }
        Some(match serde_json::from_str(body) {
            Ok(mut event) => {
                if self.json(&mut event, true) {
                    return Some(Cow::Owned(event.to_string()));
                }
                Cow::Borrowed(body)
            }
            Err(_) => self.text(body).map_or(Cow::Borrowed(body), Cow::Owned),
        })
    }
}

#[cfg(test)]
#[path = "redact_tests.rs"]
mod tests;
