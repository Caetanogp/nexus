//! Antigravity's conversation steps (`nexus_workbench::antigravity_steps`) as the workbench's events. A prompt opens a
//! turn, and a reply with no tool calls ends it. A reply with no turn open (agy answering its own task notice) opens
//! one. A tool's full output is the file agy keeps beside the conversation,
//! read up to the cap. agy's token counts reach Gateway through `antigravity_usage`, so no usage is logged here.

use std::io::Read as _;
use std::path::PathBuf;

use nexus_workbench::antigravity_steps::{Body, Status, Step, output_file};
use nexus_workbench::event::{TurnStatus, WbEvent};
use serde_json::Value;

use super::readers::{Logged, MAX_OUTPUT, MAX_TEXT, Turns, cap, input};

/// What a viewer reads for a command agy left running.
const IN_BACKGROUND: &str = "The command runs in the background.";

pub struct Antigravity {
    /// The conversation's database, beside which agy keeps the tools' output.
    database: PathBuf,
    turns: Turns,
}

impl Antigravity {
    pub fn new(database: PathBuf) -> Antigravity {
        Antigravity {
            database,
            turns: Turns::default(),
        }
    }

    pub fn step(&mut self, step: Step, now: i64, out: &mut Logged) {
        let at = step.at_ms.unwrap_or(now);
        let id = format!("agy-{}", step.idx);
        match step.body {
            Body::Prompt { text } => {
                if text.trim().is_empty() {
                    return;
                }
                // A prompt while a turn is open: that turn stopped without its answer.
                self.turns.end(at, TurnStatus::Interrupted, None, out);
                out.push((
                    at,
                    WbEvent::User {
                        text: cap(&text, MAX_TEXT).0,
                        images: vec![],
                        from: None,
                        inbox_ids: vec![],
                    },
                ));
                self.turns.start(at, id, out);
            }
            Body::Reply { text, thinking, calls } => {
                // agy answers its own task notices too, after the person's turn ended: that work is a turn of its own.
                if !self.turns.is_open() {
                    self.turns.start(at, id.clone(), out);
                }
                if !thinking.trim().is_empty() {
                    out.push((
                        at,
                        WbEvent::Thinking {
                            id: format!("{id}:thinking"),
                            text: cap(&thinking, MAX_TEXT).0,
                            parent: None,
                        },
                    ));
                }
                if !text.trim().is_empty() {
                    out.push((
                        at,
                        WbEvent::Text {
                            id: format!("{id}:text"),
                            text: cap(&text, MAX_TEXT).0,
                            parent: None,
                        },
                    ));
                }
                let ends = calls.is_empty();
                for call in calls {
                    let arguments = serde_json::from_str(&call.input).unwrap_or(Value::String(call.input));
                    out.push((
                        at,
                        WbEvent::Tool {
                            id: call.id,
                            name: call.name,
                            input: input(arguments),
                            parent: None,
                        },
                    ));
                }
                match step.status {
                    Status::Failed => self.turns.end(at, TurnStatus::Error, None, out),
                    _ if ends => self.turns.end(at, TurnStatus::Completed, None, out),
                    _ => {}
                }
            }
            Body::ToolResult { call, error } => {
                let (output, truncated) = match (step.status, error) {
                    (Status::Failed, Some(error)) => cap(&error, MAX_OUTPUT),
                    (Status::Background, _) => match self.output(step.idx) {
                        (output, _) if output.trim().is_empty() => (IN_BACKGROUND.to_string(), false),
                        read => read,
                    },
                    _ => self.output(step.idx),
                };
                out.push((
                    at,
                    WbEvent::ToolResult {
                        id: call,
                        output,
                        images: vec![],
                        is_error: step.status == Status::Failed,
                        truncated,
                        parent: None,
                    },
                ));
            }
            Body::Compacted => out.push((
                at,
                nexus_workbench::event::NoticeKind::Compacted
                    .notice("Antigravity compacted the conversation to fit its context window."),
            )),
            Body::Other => {}
        }
    }

    /// The agent exited: a turn still open ends with `status`.
    pub fn finish(&mut self, at: i64, status: TurnStatus, out: &mut Logged) {
        self.turns.end(at, status, None, out);
    }

    /// The tool result `idx`'s output, cut to the cap, and whether it was cut. Empty when agy kept none.
    fn output(&self, idx: i64) -> (String, bool) {
        let Some(file) = output_file(&self.database, idx).and_then(|path| std::fs::File::open(path).ok()) else {
            return (String::new(), false);
        };
        let mut bytes = Vec::new();
        // A little past the cap, so a longer file still reads as cut.
        if file.take(MAX_OUTPUT as u64 + 4).read_to_end(&mut bytes).is_err() {
            return (String::new(), false);
        }
        cap(&String::from_utf8_lossy(&bytes), MAX_OUTPUT)
    }
}

#[cfg(test)]
#[path = "antigravity_tests.rs"]
mod tests;
