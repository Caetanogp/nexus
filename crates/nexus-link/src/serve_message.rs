//! The session server's messages on a computer's `serve` socket: text frames, one JSON object each. The names and
//! fields follow device link v1, without its numbering: Gateway stores each session's events by `seq`, and commands by
//! id. `action`, `request` and `reply` stay JSON here; the workbench reads them with its own types.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The largest frame either side sends.
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
/// The most events one `append` holds.
pub const EVENTS_PER_APPEND: usize = 100;
/// An event whose JSON is larger than this goes as [`omitted`] under its own seq.
pub const MAX_EVENT: usize = 256 * 1024;
/// How many `append`s may wait for their `appended` at once.
pub const APPENDS_IN_FLIGHT: usize = 4;

/// What a session's list row shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub title: String,
    pub project_name: String,
    pub project_path: String,
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Value>,
}

/// One event of a session, at its zero-based number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub seq: i64,
    pub at: i64,
    pub event: Value,
}

/// What stands in for an event of `bytes` bytes that is too large to send.
pub fn omitted(bytes: usize) -> Value {
    serde_json::json!({"kind": "omitted", "reason": "too_large", "bytes": bytes})
}

/// Computer → Gateway.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Up {
    #[serde(rename = "hello")]
    Hello {
        name: String,
        generation: i64,
        capabilities: Vec<String>,
        features: Vec<String>,
    },
    #[serde(rename = "session", rename_all = "camelCase")]
    Session {
        session_id: String,
        summary: Summary,
        status: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        archived: Option<bool>,
    },
    #[serde(rename = "append", rename_all = "camelCase")]
    Append { session_id: String, events: Vec<Event> },
    #[serde(rename = "delete", rename_all = "camelCase")]
    Delete { session_id: String },
    #[serde(rename = "control", rename_all = "camelCase")]
    Control {
        session_id: String,
        enabled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    #[serde(rename = "command.state")]
    CommandState {
        id: String,
        state: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    #[serde(rename = "reply")]
    Reply { id: String, reply: Value },
    #[serde(rename = "ping")]
    Ping { t: i64 },
    #[serde(rename = "pong")]
    Pong { t: i64 },
    #[serde(rename = "bye")]
    Bye { reason: String },
}

/// A session Gateway holds, and the last seq it stored (-1 for none).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Held {
    pub session_id: String,
    pub last_seq: i64,
}

/// Gateway → computer. An unknown `type` reads as [`Down::Unknown`] and is ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Down {
    #[serde(rename = "hello", rename_all = "camelCase")]
    Hello {
        #[serde(default)]
        server_time: Value,
        #[serde(default)]
        sessions: Vec<Held>,
        /// Every phone on the account reads the session server: a sealed copy may go. Absent reads as false.
        #[serde(default)]
        viewers_ready: bool,
    },
    /// `viewersReady` changed while the socket is open. It can turn false again.
    #[serde(rename = "viewers")]
    Viewers {
        #[serde(default)]
        ready: bool,
    },
    #[serde(rename = "stored", rename_all = "camelCase")]
    Stored {
        #[serde(default)]
        session_id: Option<String>,
    },
    #[serde(rename = "appended", rename_all = "camelCase")]
    Appended {
        session_id: String,
        last_seq: i64,
        #[serde(default)]
        placeholders: Vec<i64>,
    },
    #[serde(rename = "command", rename_all = "camelCase")]
    Command {
        id: String,
        session_id: String,
        action: Value,
        device: String,
        #[serde(default)]
        issued_at: Value,
        /// When Gateway's queue drops the command, when it says.
        #[serde(default)]
        expires_at: Value,
    },
    /// `request` is the bare operation; the computer builds the request body around it.
    #[serde(rename = "request", rename_all = "camelCase")]
    Request {
        id: String,
        request: Value,
        device: String,
        /// When Gateway stops waiting for the reply, when it says.
        #[serde(default)]
        expires_at: Value,
    },
    #[serde(rename = "watching", rename_all = "camelCase")]
    Watching { session_id: String, viewers: u32 },
    #[serde(rename = "error", rename_all = "camelCase")]
    Error {
        code: String,
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        expected: Option<i64>,
        #[serde(default)]
        id: Option<String>,
    },
    #[serde(rename = "ping")]
    Ping { t: i64 },
    #[serde(rename = "pong")]
    Pong { t: i64 },
    #[serde(rename = "bye")]
    Bye { reason: String },
    #[serde(other)]
    Unknown,
}

/// A time Gateway sends: Unix milliseconds, or RFC 3339. None for anything else.
pub fn time_ms(value: &Value) -> Option<i64> {
    if let Some(ms) = value.as_i64() {
        return Some(ms);
    }
    let text = value.as_str()?;
    let at = time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).ok()?;
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn messages_read_and_write_as_the_session_server_names_them() {
        let append = Up::Append {
            session_id: "s".into(),
            events: vec![Event {
                seq: 0,
                at: 5,
                event: omitted(300_000),
            }],
        };
        assert_eq!(
            serde_json::to_value(&append).expect("json"),
            json!({"type": "append", "sessionId": "s", "events": [
                {"seq": 0, "at": 5, "event": {"kind": "omitted", "reason": "too_large", "bytes": 300_000}}
            ]})
        );
        let gap: Down =
            serde_json::from_value(json!({"type": "error", "code": "seq_gap", "sessionId": "s", "expected": 4}))
                .expect("error");
        assert_eq!(
            gap,
            Down::Error {
                code: "seq_gap".into(),
                session_id: Some("s".into()),
                expected: Some(4),
                id: None
            }
        );
        let later: Down = serde_json::from_value(json!({"type": "someday", "x": 1})).expect("unknown");
        assert_eq!(later, Down::Unknown);
    }

    #[test]
    fn viewers_ready_reads_false_unless_gateway_says_true() {
        let ready = |down: Value| match serde_json::from_value::<Down>(down).expect("down") {
            Down::Hello { viewers_ready, .. } => viewers_ready,
            Down::Viewers { ready } => ready,
            other => panic!("{other:?}"),
        };
        assert!(!ready(json!({"type": "hello", "sessions": []})), "an older Gateway");
        assert!(ready(json!({"type": "hello", "viewersReady": true})));
        assert!(!ready(json!({"type": "viewers"})));
        assert!(ready(json!({"type": "viewers", "ready": true})));
        assert!(!ready(json!({"type": "viewers", "ready": false})));
    }

    #[test]
    fn gateway_times_read_as_milliseconds_or_rfc_3339() {
        assert_eq!(time_ms(&json!(1_764_842_400_123_i64)), Some(1_764_842_400_123));
        assert_eq!(time_ms(&json!("2025-12-04T10:00:00.123Z")), Some(1_764_842_400_123));
        assert_eq!(time_ms(&json!("yesterday")), None);
        assert_eq!(time_ms(&Value::Null), None);
    }
}
