//! Reads the steps of an Antigravity (`agy`) conversation from its database, `<profile>/conversations/<id>.db`, so the
//! CLI's session log can show an `agy` run as it shows Claude Code's and Codex's.
//!
//! agy publishes no schema for these files. Each row of `steps` holds one step: its `idx`, its `step_type`, its
//! `status` and a protobuf `step_payload`. The field numbers below were read from conversations agy wrote. Only the
//! fields a viewer draws are decoded: the person's prompts, the model's text, thinking and tool calls, the tools'
//! results and the compactions. A step that does not decode on these paths reads as [`Body::Other`], so a change in
//! agy hides that step and never shows a wrong one.

use std::path::{Path, PathBuf};

use crate::antigravity_usage::open;
use crate::protobuf::{Fields, Malformed, Wire};

/// `step_type` of the person's prompt. Its text is 19.2.
const PROMPT: i64 = 14;
/// `step_type` of a model reply. 20.1 is its text, 20.3 its thinking and 20.7 its tool calls.
const REPLY: i64 = 15;
/// `step_type` of agy's summary of the conversation, written when it compacts its context.
const COMPACTED: i64 = 23;
/// `step_type` of a tool's result, for every tool. 5.4 names its call, and 31.2 holds its error.
const TOOL_RESULT: i64 = 132;

/// A step agy has finished writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// `status` 3.
    Done,
    /// `status` 6: a command agy moved to the background, still running.
    Background,
    /// `status` 7.
    Failed,
}

impl Status {
    /// The status of a settled step. `None` for one agy may still write (generating, waiting for the person) or a
    /// status this reader does not know.
    fn settled(code: i64) -> Option<Status> {
        match code {
            3 => Some(Status::Done),
            6 => Some(Status::Background),
            7 => Some(Status::Failed),
            _ => None,
        }
    }
}

/// A tool call in a model reply (20.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    /// 20.7.1. A tool result names its call by this id (5.4.1).
    pub id: String,
    /// 20.7.2.
    pub name: String,
    /// 20.7.3: the arguments as agy wrote them, a JSON object.
    pub input: String,
}

/// What a step holds, by its `step_type`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Prompt {
        text: String,
    },
    Reply {
        text: String,
        thinking: String,
        calls: Vec<Call>,
    },
    ToolResult {
        /// The call it answers (5.4.1).
        call: String,
        /// The tool's error (31.2), when it failed.
        error: Option<String>,
    },
    Compacted,
    /// A step the session log does not show (agy's own bookkeeping, a task notice), or one that did not decode.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub idx: i64,
    /// When agy wrote it (5.1), in milliseconds since the epoch.
    pub at_ms: Option<i64>,
    pub status: Status,
    pub body: Body,
}

/// The steps of the conversation database at `path` from `idx` `from` on, in order. Reading stops before the first
/// step that is not settled, unless `everything`: then such a step reads as [`Status::Done`], as it stands (the run
/// ended, and agy writes no more).
pub fn read(path: &Path, from: i64, everything: bool) -> Result<Vec<Step>, String> {
    let unreadable = |_| "the conversation file could not be read".to_string();
    let db = open(path).map_err(|_| "the conversation file could not be opened".to_string())?;
    let mut statement = db
        .prepare("SELECT idx, step_type, status, step_payload FROM steps WHERE idx >= ?1 ORDER BY idx")
        .map_err(unreadable)?;
    let rows = statement
        .query_map([from], |row| {
            let payload = row.get_ref(3)?.as_blob().ok().map(<[u8]>::to_vec);
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                payload,
            ))
        })
        .map_err(unreadable)?;
    let mut steps = Vec::new();
    for row in rows {
        let (idx, kind, status, payload) = row.map_err(unreadable)?;
        let status = match Status::settled(status) {
            Some(status) => status,
            None if everything => Status::Done,
            None => break,
        };
        let (at_ms, body) = payload
            .and_then(|payload| decode(kind, &payload).ok())
            .unwrap_or((None, Body::Other));
        steps.push(Step {
            idx,
            at_ms,
            status,
            body,
        });
    }
    Ok(steps)
}

/// The file where agy keeps the full output of the tool result `idx` of the conversation whose database is at
/// `database`: `<profile>/brain/<id>/.system_generated/steps/<idx>/output.txt`. Built from the database's own path, never
/// from a path a step names.
pub fn output_file(database: &Path, idx: i64) -> Option<PathBuf> {
    let id = database.file_stem()?.to_str()?;
    let profile = database.parent()?.parent()?;
    Some(
        profile
            .join("brain")
            .join(id)
            .join(".system_generated")
            .join("steps")
            .join(idx.to_string())
            .join("output.txt"),
    )
}

/// Calls `each` with every field of `message`.
fn fields<'a>(
    message: &'a [u8],
    mut each: impl FnMut(u64, Wire<'a>) -> Result<(), Malformed>,
) -> Result<(), Malformed> {
    let mut fields = Fields::of(message);
    while let Some((field, value)) = fields.next()? {
        each(field, value)?;
    }
    Ok(())
}

/// A length-delimited field's bytes; another wire type on the walked path is malformed.
fn bytes(value: Wire<'_>) -> Result<&[u8], Malformed> {
    match value {
        Wire::Delimited(bytes) => Ok(bytes),
        _ => Err(Malformed),
    }
}

fn text(value: Wire<'_>) -> Result<String, Malformed> {
    Ok(String::from_utf8_lossy(bytes(value)?).into_owned())
}

fn varint(value: Wire<'_>) -> Result<u64, Malformed> {
    match value {
        Wire::Varint(value) => Ok(value),
        _ => Err(Malformed),
    }
}

/// The step's time and body. The metadata (5) is common to every step: 5.1 is its time, a `Timestamp`, and 5.4 the
/// tool call a result answers.
fn decode(kind: i64, payload: &[u8]) -> Result<(Option<i64>, Body), Malformed> {
    let mut at_ms = None;
    let mut call = None;
    let mut body = match kind {
        PROMPT => Body::Prompt { text: String::new() },
        REPLY => Body::Reply {
            text: String::new(),
            thinking: String::new(),
            calls: Vec::new(),
        },
        TOOL_RESULT => Body::ToolResult {
            call: String::new(),
            error: None,
        },
        COMPACTED => Body::Compacted,
        _ => return Ok((None, Body::Other)),
    };
    fields(payload, |field, value| {
        match (field, &mut body) {
            (5, _) => fields(bytes(value)?, |field, value| {
                match field {
                    1 => at_ms = Some(timestamp(bytes(value)?)?),
                    4 => fields(bytes(value)?, |field, value| {
                        if field == 1 {
                            call = Some(text(value)?);
                        }
                        Ok(())
                    })?,
                    _ => {}
                }
                Ok(())
            })?,
            (19, Body::Prompt { text: prompt }) => fields(bytes(value)?, |field, value| {
                if field == 2 {
                    *prompt = text(value)?;
                }
                Ok(())
            })?,
            (
                20,
                Body::Reply {
                    text: reply,
                    thinking,
                    calls,
                },
            ) => fields(bytes(value)?, |field, value| {
                match field {
                    1 => *reply = text(value)?,
                    3 => *thinking = text(value)?,
                    7 => calls.push(tool_call(bytes(value)?)?),
                    _ => {}
                }
                Ok(())
            })?,
            (31, Body::ToolResult { error, .. }) => fields(bytes(value)?, |field, value| {
                if field == 2 {
                    *error = Some(text(value)?);
                }
                Ok(())
            })?,
            _ => {}
        }
        Ok(())
    })?;
    if let Body::ToolResult { call: answers, .. } = &mut body {
        // A result that names no call cannot be shown beside one.
        *answers = call.ok_or(Malformed)?;
    }
    Ok((at_ms, body))
}

/// A `google.protobuf.Timestamp` in milliseconds since the epoch.
fn timestamp(message: &[u8]) -> Result<i64, Malformed> {
    let (mut seconds, mut nanos) = (0u64, 0u64);
    fields(message, |field, value| {
        match field {
            1 => seconds = varint(value)?,
            2 => nanos = varint(value)?,
            _ => {}
        }
        Ok(())
    })?;
    let seconds = i64::try_from(seconds).map_err(|_| Malformed)?;
    seconds
        .checked_mul(1000)
        .and_then(|ms| ms.checked_add(i64::try_from(nanos / 1_000_000).ok()?))
        .ok_or(Malformed)
}

fn tool_call(message: &[u8]) -> Result<Call, Malformed> {
    let mut call = Call {
        id: String::new(),
        name: String::new(),
        input: String::new(),
    };
    fields(message, |field, value| {
        match field {
            1 => call.id = text(value)?,
            2 => call.name = text(value)?,
            3 => call.input = text(value)?,
            _ => {}
        }
        Ok(())
    })?;
    if call.id.is_empty() || call.name.is_empty() {
        return Err(Malformed);
    }
    Ok(call)
}

#[cfg(test)]
#[path = "antigravity_steps_tests.rs"]
mod tests;
