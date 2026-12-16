use serde_json::{Map, Value};

use super::{Bound, TOKEN_PREFIX};

const REDACTED: &str = "[redacted]";
const CHUNK_TEXT: &str = "/params/update/content/text";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stream {
    Message,
    Thought,
    Echo,
}

#[derive(Default)]
pub(super) struct Streams {
    agent: Matcher,
    echo: Matcher,
    last: Option<Stream>,
}

#[derive(Default)]
struct Matcher {
    matched: usize,
    delivered: usize,
}

impl Matcher {
    fn redact(&mut self, text: &str, token: &str) -> String {
        let mut safe = String::with_capacity(text.len());
        for character in text.chars() {
            if character == char::from(token.as_bytes()[self.matched]) {
                self.matched += 1;
                if self.matched == token.len() {
                    safe.push_str(REDACTED);
                    *self = Self::default();
                }
                continue;
            }
            if self.matched > TOKEN_PREFIX.len() {
                safe.push_str(REDACTED);
            } else {
                safe.push_str(&TOKEN_PREFIX[self.delivered..self.matched]);
            }
            *self = Self::default();
            if character == char::from(token.as_bytes()[0]) {
                self.matched = 1;
            } else {
                safe.push(character);
            }
        }
        safe
    }

    fn public_tail(&mut self) -> Option<&'static str> {
        // Keep a complete public marker and all matched private bytes in state across blocks.
        if self.delivered == self.matched || self.matched >= TOKEN_PREFIX.len() {
            return None;
        }
        let tail = &TOKEN_PREFIX[self.delivered..self.matched];
        self.delivered = self.matched;
        Some(tail)
    }

    fn finish(&mut self) -> Option<&'static str> {
        let tail = if self.matched > TOKEN_PREFIX.len() {
            Some(REDACTED)
        } else if self.delivered < self.matched {
            Some(&TOKEN_PREFIX[self.delivered..self.matched])
        } else {
            None
        };
        *self = Self::default();
        tail
    }
}

impl Bound {
    pub(crate) fn redact_frame(
        &mut self,
        message: &mut Value,
        eligible: bool,
        echo: bool,
    ) -> Option<(Stream, &'static str)> {
        let stream = match message.pointer("/params/update/sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") if eligible => Some(Stream::Message),
            Some("agent_thought_chunk") if eligible => Some(Stream::Thought),
            Some("user_message_chunk") if eligible && echo => Some(Stream::Echo),
            _ => None,
        };
        let token = &self.capability.token;
        let mut tail = None;
        if let Some((stream, Value::String(text))) = stream.zip(message.pointer_mut(CHUNK_TEXT)) {
            if stream == Stream::Echo {
                *text = self.redaction.echo.redact(text, token);
            } else {
                if let Some(previous) = self.redaction.last.replace(stream)
                    && previous != stream
                {
                    tail = self.redaction.agent.public_tail().map(|text| (previous, text));
                }
                *text = self.redaction.agent.redact(text, token);
            }
        }
        redact_value(message, token);
        tail
    }

    pub(crate) fn public_tail(&mut self) -> Option<(Stream, &'static str)> {
        self.redaction.last.zip(self.redaction.agent.public_tail())
    }

    pub(crate) fn finish_echo(&mut self) -> Option<&'static str> {
        self.redaction.echo.finish()
    }

    pub(crate) fn finish_agent(&mut self) -> Option<(Stream, &'static str)> {
        self.redaction.last.take().zip(self.redaction.agent.finish())
    }
}

fn redact_string(text: &mut String, token: &str) {
    if text.contains(token) {
        *text = text.replace(token, REDACTED);
    }
}

fn redact_value(value: &mut Value, token: &str) {
    match value {
        Value::String(text) => redact_string(text, token),
        Value::Array(items) => items.iter_mut().for_each(|item| redact_value(item, token)),
        Value::Object(fields) => redact_fields(fields, token),
        Value::Null | Value::Bool(_) | Value::Number(_) => (),
    }
}

pub(super) fn redact_fields(fields: &mut Map<String, Value>, token: &str) {
    if fields.keys().any(|key| key.contains(token)) {
        for (mut key, mut value) in std::mem::take(fields) {
            redact_string(&mut key, token);
            redact_value(&mut value, token);
            fields.insert(key, value);
        }
    } else {
        fields.values_mut().for_each(|item| redact_value(item, token));
    }
}
