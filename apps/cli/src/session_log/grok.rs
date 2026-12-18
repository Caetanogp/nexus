//! Grok's transcript as the workbench's events: `<GROK_HOME>/sessions/<folder>/<id>/updates.jsonl`, one ACP
//! `session/update` (or Grok's `_x.ai/session/update`) notification a line. Grok writes a prompt, the answer's text and
//! thinking in chunks, each tool call and its updates, and the turn's usage when the turn completes. A turn the person
//! stopped writes no end, so the next prompt ends it.

use nexus_workbench::event::{TurnStatus, WbEvent};
use serde_json::Value;

use super::readers::{Logged, MAX_OUTPUT, MAX_TEXT, Reader, Turns, cap, input};

/// Grok counts a cost in ticks: 10^10 of them make one US dollar.
const TICKS_PER_USD: f64 = 1e10;

/// Text or thinking that arrives in chunks, joined until something else arrives.
#[derive(PartialEq)]
enum Chunked {
    Text,
    Thinking,
}

pub struct Grok {
    turns: Turns,
    items: u64,
    pending: Option<(Chunked, i64, String)>,
}

impl Grok {
    pub fn new() -> Grok {
        Grok {
            turns: Turns::default(),
            items: 0,
            pending: None,
        }
    }

    fn next_id(&mut self, kind: &str) -> String {
        self.items += 1;
        format!("grok-{kind}-{}", self.items)
    }

    /// Logs the text or thinking joined so far.
    fn flush(&mut self, out: &mut Logged) {
        let Some((kind, at, text)) = self.pending.take() else {
            return;
        };
        if text.trim().is_empty() {
            return;
        }
        let text = cap(&text, MAX_TEXT).0;
        let event = match kind {
            Chunked::Text => WbEvent::Text {
                id: self.next_id("text"),
                text,
                parent: None,
            },
            Chunked::Thinking => WbEvent::Thinking {
                id: self.next_id("thinking"),
                text,
                parent: None,
            },
        };
        out.push((at, event));
    }

    fn chunk(&mut self, kind: Chunked, at: i64, text: &str, out: &mut Logged) {
        match &mut self.pending {
            Some((open, _, joined)) if *open == kind => joined.push_str(text),
            _ => {
                self.flush(out);
                self.pending = Some((kind, at, text.to_string()));
            }
        }
    }

    fn usage(&mut self, at: i64, usage: &Value, out: &mut Logged) {
        let models = usage.get("modelUsage").and_then(Value::as_object);
        for (model, counts) in models.into_iter().flatten() {
            let count = |key: &str| counts.get(key).and_then(Value::as_u64).unwrap_or(0);
            // Grok counts cached input inside its input; the log counts it apart, as Claude Code does.
            let cached = count("cachedReadTokens");
            let cost = count("costUsdTicks") as f64 / TICKS_PER_USD;
            self.turns.spent(cost);
            out.push((
                at,
                WbEvent::Usage {
                    model: model.clone(),
                    input_tokens: count("inputTokens").saturating_sub(cached),
                    output_tokens: count("outputTokens"),
                    cache_read_tokens: cached,
                    cache_write_tokens: count("cacheCreationTokens"),
                    cache_writes: None,
                    cost_usd: cost,
                    parent: None,
                },
            ));
        }
    }
}

fn text_of(update: &Value) -> &str {
    update
        .pointer("/content/text")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// A tool's output as Grok shows it: its content blocks' text, else what it gave the model.
fn tool_output(update: &Value) -> String {
    let texts: Vec<&str> = update
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|block| block.pointer("/content/text").and_then(Value::as_str))
        .collect();
    if !texts.is_empty() {
        return texts.join("\n");
    }
    update
        .pointer("/rawOutput/output_for_prompt")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

impl Reader for Grok {
    fn line(&mut self, line: &Value, now: i64, out: &mut Logged) {
        let at = line
            .get("timestamp_us")
            .and_then(Value::as_i64)
            .map_or(now, |micros| micros / 1000);
        let Some(update) = line.pointer("/params/update") else {
            return;
        };
        let kind = update.get("sessionUpdate").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "agent_message_chunk" => return self.chunk(Chunked::Text, at, text_of(update), out),
            "agent_thought_chunk" => return self.chunk(Chunked::Thinking, at, text_of(update), out),
            "user_message_chunk" | "tool_call" | "tool_call_update" | "turn_completed" => self.flush(out),
            // Grok's bookkeeping: hooks it ran, its background tasks, plans, the commands it offers.
            _ => return,
        }
        match kind {
            "user_message_chunk" => {
                let text = text_of(update);
                if text.trim().is_empty() {
                    return;
                }
                self.turns.end(at, TurnStatus::Interrupted, None, out);
                out.push((
                    at,
                    WbEvent::User {
                        text: cap(text, MAX_TEXT).0,
                        images: vec![],
                        from: None,
                        inbox_ids: vec![],
                    },
                ));
                let id = self.next_id("turn");
                self.turns.start(at, id, out);
            }
            "tool_call" => {
                let name = update
                    .pointer("/_meta/x.ai~1tool/name")
                    .or_else(|| update.get("title"))
                    .and_then(Value::as_str)
                    .unwrap_or("tool");
                out.push((
                    at,
                    WbEvent::Tool {
                        id: update
                            .get("toolCallId")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        name: name.to_string(),
                        input: input(update.get("rawInput").cloned().unwrap_or(Value::Null)),
                        parent: None,
                    },
                ));
            }
            "tool_call_update" => {
                let status = update.get("status").and_then(Value::as_str);
                if !matches!(status, Some("completed" | "failed")) {
                    return;
                }
                let exit = update.pointer("/rawOutput/exit_code").and_then(Value::as_i64);
                let (output, truncated) = cap(&tool_output(update), MAX_OUTPUT);
                out.push((
                    at,
                    WbEvent::ToolResult {
                        id: update
                            .get("toolCallId")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        output,
                        images: vec![],
                        is_error: status == Some("failed") || exit.is_some_and(|code| code != 0),
                        truncated,
                        parent: None,
                    },
                ));
            }
            _ => {
                if let Some(usage) = update.get("usage") {
                    self.usage(at, usage, out);
                }
                let status = match update.get("stop_reason").and_then(Value::as_str) {
                    Some("cancelled") => TurnStatus::Interrupted,
                    _ => TurnStatus::Completed,
                };
                let cursor = update.get("prompt_id").and_then(Value::as_str).map(String::from);
                self.turns.end(at, status, cursor, out);
            }
        }
    }

    fn settle(&mut self, out: &mut Logged) {
        self.flush(out);
    }

    fn finish(&mut self, at: i64, status: TurnStatus, out: &mut Logged) {
        self.flush(out);
        self.turns.end(at, status, None, out);
    }
}

#[cfg(test)]
#[path = "grok_tests.rs"]
mod tests;
