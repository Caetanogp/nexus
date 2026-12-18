//! OpenCode's messages, read from the run's server (`opencode_remote::Api`), as the workbench's events. A person's
//! message opens a turn, or steers the open one. An assistant message holds the call's thinking, text, tool calls with
//! their results, and its usage. `idle` ends the turn with its outcome.
//!
//! A message is read once it is settled: an assistant message when its call completed and each of its tools has a
//! result. The thread's mark counts the messages read, and the reader keeps the last one's id, so the next read asks
//! the server only for newer ones.

use nexus_workbench::event::{TurnStatus, WbEvent};
use serde_json::Value;

use super::readers::{Logged, MAX_OUTPUT, MAX_TEXT, Turns, cap, input};
use crate::opencode_remote::Api;

pub struct Opencode {
    api: Api,
    session: String,
    /// The id of the last message read, once known.
    last: Option<String>,
    turns: Turns,
}

fn str_of<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn time(message: &Value, key: &str) -> Option<i64> {
    message
        .pointer(&format!("/time/{key}"))
        .and_then(Value::as_f64)
        .map(|ms| ms as i64)
}

fn tokens(message: &Value, pointer: &str) -> u64 {
    message.pointer(pointer).and_then(Value::as_u64).unwrap_or(0)
}

/// Whether OpenCode is done with `message`: an assistant message's call completed, and each tool has its result.
pub fn settled(message: &Value) -> bool {
    if str_of(message, "type") != Some("assistant") {
        return true;
    }
    time(message, "completed").is_some()
        && message
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|block| str_of(block, "type") == Some("tool"))
            .all(|tool| {
                matches!(
                    tool.pointer("/state/status").and_then(Value::as_str),
                    Some("completed" | "error")
                )
            })
}

impl Opencode {
    pub fn new(api: Api, session: String) -> Opencode {
        Opencode {
            api,
            session,
            last: None,
            turns: Turns::default(),
        }
    }

    /// Reads the messages after the thread's mark (`read`: how many were read before). Returns their events and how
    /// many messages they cover. `ended`: the agent exited, so a message left unsettled is read as it stands.
    pub async fn read(&mut self, read: u64, now: i64, ended: bool) -> Result<(Logged, u64), String> {
        let messages = self.api.messages_after(&self.session, self.last.as_deref()).await?;
        // A resumed thread: its first read skips what an earlier run already logged.
        let skip = if self.last.is_none() {
            usize::try_from(read).unwrap_or(usize::MAX).min(messages.len())
        } else {
            0
        };
        if skip > 0 {
            self.last = messages[skip - 1].get("id").and_then(Value::as_str).map(String::from);
        }
        let mut out = Vec::new();
        let mut taken = 0;
        for message in &messages[skip..] {
            if !ended && !settled(message) {
                break;
            }
            self.message(message, now, &mut out);
            self.last = message.get("id").and_then(Value::as_str).map(String::from);
            taken += 1;
        }
        Ok((out, taken))
    }

    pub fn message(&mut self, message: &Value, now: i64, out: &mut Logged) {
        let id = str_of(message, "id").unwrap_or_default().to_string();
        let at = time(message, "created").unwrap_or(now);
        match str_of(message, "type").unwrap_or_default() {
            "user" => {
                let text = message
                    .get("text")
                    .or_else(|| message.pointer("/payload/text"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if text.trim().is_empty() {
                    return;
                }
                out.push((
                    at,
                    WbEvent::User {
                        text: cap(text, MAX_TEXT).0,
                        images: vec![],
                        from: None,
                        inbox_ids: vec![],
                    },
                ));
                // A message while a turn runs steers it.
                if !self.turns.is_open() {
                    self.turns.start(at, id, out);
                }
            }
            "assistant" => self.assistant(message, id, at, out),
            "idle" => {
                let ended = time(message, "created").unwrap_or(now);
                let status = match str_of(message, "outcome") {
                    Some("succeeded") => TurnStatus::Completed,
                    Some("interrupted") => TurnStatus::Interrupted,
                    _ => TurnStatus::Error,
                };
                if let Some(error) = message.pointer("/error/message").and_then(Value::as_str) {
                    out.push((
                        ended,
                        WbEvent::Error {
                            text: cap(error, MAX_TEXT).0,
                            detail: None,
                        },
                    ));
                }
                self.turns.end(ended, status, None, out);
            }
            "compaction" => out.push((
                at,
                WbEvent::Notice {
                    text: "OpenCode compacted the conversation to fit its context window.".into(),
                },
            )),
            "model-switched" => {
                let model = message
                    .pointer("/model/id")
                    .or_else(|| message.get("model"))
                    .and_then(Value::as_str);
                if let Some(model) = model {
                    out.push((
                        at,
                        WbEvent::Notice {
                            text: format!("OpenCode now runs {model}."),
                        },
                    ));
                }
            }
            _ => {}
        }
    }

    fn assistant(&mut self, message: &Value, id: String, at: i64, out: &mut Logged) {
        if !self.turns.is_open() {
            self.turns.start(at, id.clone(), out);
        }
        let done = time(message, "completed").unwrap_or(at);
        for (index, block) in message
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let text = str_of(block, "text").unwrap_or_default();
            match str_of(block, "type").unwrap_or_default() {
                "reasoning" if !text.trim().is_empty() => out.push((
                    at,
                    WbEvent::Thinking {
                        id: format!("{id}:{index}"),
                        text: cap(text, MAX_TEXT).0,
                        parent: None,
                    },
                )),
                "text" if !text.trim().is_empty() => out.push((
                    at,
                    WbEvent::Text {
                        id: format!("{id}:{index}"),
                        text: cap(text, MAX_TEXT).0,
                        parent: None,
                    },
                )),
                "tool" => tool(block, &format!("{id}:{index}"), at, done, out),
                _ => {}
            }
        }
        let used = [
            tokens(message, "/tokens/input"),
            tokens(message, "/tokens/output") + tokens(message, "/tokens/reasoning"),
            tokens(message, "/tokens/cache/read"),
            tokens(message, "/tokens/cache/write"),
        ];
        if used.iter().any(|count| *count > 0) {
            let cost = message.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
            self.turns.spent(cost);
            out.push((
                done,
                WbEvent::Usage {
                    model: message
                        .pointer("/model/id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    input_tokens: used[0],
                    output_tokens: used[1],
                    cache_read_tokens: used[2],
                    cache_write_tokens: used[3],
                    cache_writes: None,
                    cost_usd: cost,
                    parent: None,
                },
            ));
        }
    }

    /// The agent exited: a turn still open ends with `status`.
    pub fn finish(&mut self, at: i64, status: TurnStatus, out: &mut Logged) {
        self.turns.end(at, status, None, out);
    }
}

/// A tool call, and its result once OpenCode has one.
fn tool(block: &Value, fallback: &str, at: i64, done: i64, out: &mut Logged) {
    let id = str_of(block, "id").unwrap_or(fallback).to_string();
    let state = block.get("state").unwrap_or(&Value::Null);
    out.push((
        at,
        WbEvent::Tool {
            id: id.clone(),
            name: str_of(block, "name").unwrap_or("tool").to_string(),
            input: input(state.get("input").cloned().unwrap_or(Value::Null)),
            parent: None,
        },
    ));
    let is_error = match str_of(state, "status") {
        Some("completed") => false,
        Some("error") => true,
        _ => return,
    };
    let content: Vec<&str> = state
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|part| str_of(part, "type") == Some("text"))
        .filter_map(|part| str_of(part, "text"))
        .collect();
    let text = match (
        content.is_empty(),
        state.pointer("/error/message").and_then(Value::as_str),
    ) {
        (true, Some(error)) => error.to_string(),
        _ => content.join("\n"),
    };
    let (output, truncated) = cap(&text, MAX_OUTPUT);
    let ran = block
        .pointer("/time/completed")
        .and_then(Value::as_f64)
        .map_or(done, |ms| ms as i64);
    out.push((
        ran,
        WbEvent::ToolResult {
            id,
            output,
            images: vec![],
            is_error,
            truncated,
            parent: None,
        },
    ));
}

#[cfg(test)]
#[path = "opencode_tests.rs"]
mod tests;
