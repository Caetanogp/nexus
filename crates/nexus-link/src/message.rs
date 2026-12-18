//! The link's JSON messages (LINK.md, Messages). A message of an unknown `type` reads as [`Message::Unknown`] and is
//! ignored; unknown fields are ignored. `request`, `reply` and `action` carry the same JSON as the mailbox's sealed
//! bodies, so they stay JSON here and the workbench reads them with its own types.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Message {
    #[serde(rename = "auth")]
    Auth(Auth),
    #[serde(rename = "hello")]
    Hello(Hello),
    #[serde(rename = "ping")]
    Ping { t: i64 },
    #[serde(rename = "pong")]
    Pong { t: i64 },
    #[serde(rename = "request")]
    Request { id: String, request: Value },
    #[serde(rename = "reply")]
    Reply { id: String, reply: Value },
    #[serde(rename = "command")]
    Command(Command),
    #[serde(rename = "command.state")]
    CommandState(CommandState),
    #[serde(rename = "watch")]
    Watch(Watch),
    #[serde(rename = "events")]
    Events(Events),
    #[serde(rename = "thread")]
    Thread(Thread),
    #[serde(rename = "unwatch")]
    Unwatch {
        #[serde(rename = "threadId")]
        thread_id: String,
    },
    #[serde(rename = "control")]
    Control(Control),
    #[serde(rename = "error")]
    Error(ErrorMessage),
    /// The highest numbered message processed (LINK.md, Reliability).
    #[serde(rename = "ack")]
    Ack { n: u64 },
    /// Sent right before an intentional close, with why ([`Bye`]).
    #[serde(rename = "bye")]
    Bye { reason: String },
    #[serde(other)]
    Unknown,
}

/// The feature that resumes a link session after a drop (LINK.md, Reliability).
pub const RESUME: &str = "resume";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Auth {
    pub device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer: Option<String>,
    pub sig: String,
    /// The features this side offers: [`RESUME`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    /// The phone's session to resume, and the highest number it processed from the computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<Resume>,
    /// What kind of controller this is, as it says itself: [`BROWSER`], or none for a phone or a computer. It only
    /// narrows what the controller may do: a browser also needs the organization's "Open sessions in a browser".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
}

/// `auth.client` of a controller in a web browser.
pub const BROWSER: &str = "browser";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resume {
    pub session: String,
    pub n: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub name: String,
    pub generation: i64,
    pub capabilities: Vec<String>,
    pub direct: Vec<String>,
    pub server_time: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed: Option<bool>,
    /// With `resumed: true`: the highest number the computer processed from the phone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u64>,
    /// The direct listener over TLS (LINK.md 10.9): present only while `direct` is non-empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_tls: Option<DirectTls>,
}

/// `hello.directTls`: the pin of the direct listener's certificate, and `direct`'s URLs with the scheme `wss`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectTls {
    /// `base64url(SHA-256(certificate DER))`, no padding.
    pub cert: String,
    pub urls: Vec<String>,
}

impl DirectTls {
    /// The TLS twin of `direct`: the same addresses, port and order, with `wss`. None when `direct` is empty.
    pub fn beside(cert: &str, direct: &[String]) -> Option<DirectTls> {
        let urls: Vec<String> = direct
            .iter()
            .filter_map(|url| url.strip_prefix("ws://"))
            .map(|rest| format!("wss://{rest}"))
            .collect();
        (!urls.is_empty()).then(|| DirectTls {
            cert: cert.into(),
            urls,
        })
    }
}

/// Why a side closes the link on purpose: the `reason` of a `bye`, and the WebSocket close code that stands for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bye {
    /// Not a `bye` reason: a protocol error (a gap in the numbering, a message that does not open).
    Protocol,
    Replaced,
    Revoked,
    RemoteControlOff,
    Policy,
    ComputerSleeping,
    ShuttingDown,
    SignedOut,
    /// The person has not allowed this device on this computer yet: the computer asks them now.
    NotAllowed,
}

impl Bye {
    pub fn reason(self) -> &'static str {
        match self {
            Bye::Protocol => "protocol",
            Bye::Replaced => "replaced",
            Bye::Revoked => "revoked",
            Bye::RemoteControlOff => "remote_control_off",
            Bye::Policy => "policy",
            Bye::ComputerSleeping => "computer_sleeping",
            Bye::ShuttingDown => "shutting_down",
            Bye::SignedOut => "signed_out",
            Bye::NotAllowed => "not_allowed",
        }
    }

    /// The close code: 4000 protocol, 4001 replaced, 4002 revoked, 4003 remote_control_off, 4004 policy,
    /// 4005 computer_sleeping, 4006 shutting_down, 4007 not_allowed. Signed out closes as revoked: the link's access
    /// ended.
    pub fn code(self) -> u16 {
        match self {
            Bye::Protocol => 4000,
            Bye::Replaced => 4001,
            Bye::Revoked | Bye::SignedOut => 4002,
            Bye::RemoteControlOff => 4003,
            Bye::Policy => 4004,
            Bye::ComputerSleeping => 4005,
            Bye::ShuttingDown => 4006,
            Bye::NotAllowed => 4007,
        }
    }

    /// Whether a `bye` goes before the close. A protocol error has none.
    pub fn says_bye(self) -> bool {
        self != Bye::Protocol
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    pub id: String,
    pub thread_id: String,
    pub action: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandState {
    pub id: String,
    /// `claimed`, `completed` or `rejected`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Watch {
    pub thread_id: String,
    /// The last event number the phone has; none or a negative number for the whole session.
    #[serde(default)]
    pub after: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Events {
    pub thread_id: String,
    pub events: Vec<Value>,
}

/// A session's summary: its id, then whatever the computer says (`title`, `status`, `lastSeq`, …).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub thread_id: String,
    #[serde(flatten)]
    pub summary: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Control {
    pub thread_id: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The watch the error is about (`unknown_thread`, `content_stays`, a watch that ended): the phone drops it.
    #[serde(default, rename = "threadId", skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The most events one `events` message holds.
pub const EVENTS_PER_MESSAGE: usize = 100;

impl Message {
    /// Reads one joined document. An unknown `type` reads as [`Message::Unknown`]. A known type whose fields do not
    /// fit, or JSON that is not such an object, is an error.
    pub fn read(json: &[u8]) -> Result<Message, serde_json::Error> {
        serde_json::from_slice(json)
    }

    /// Whether this message carries a number `n` on a resumable link: all but `auth`, `hello`, `ping`, `pong`, `ack` and
    /// `bye`.
    pub fn numbered(&self) -> bool {
        !matches!(
            self,
            Message::Auth(_)
                | Message::Hello(_)
                | Message::Ping { .. }
                | Message::Pong { .. }
                | Message::Ack { .. }
                | Message::Bye { .. }
                | Message::Unknown
        )
    }

    pub fn error(id: Option<String>, code: &str, message: Option<&str>) -> Message {
        Message::Error(ErrorMessage {
            id,
            thread_id: None,
            code: code.into(),
            message: message.map(String::from),
        })
    }

    /// An error about the watch of `thread`: the phone drops that watch.
    pub fn watch_error(thread: &str, code: &str, message: &str) -> Message {
        Message::Error(ErrorMessage {
            id: None,
            thread_id: Some(thread.into()),
            code: code.into(),
            message: Some(message.into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn messages_read_and_write_as_the_contract_names_them() {
        let state = Message::CommandState(CommandState {
            id: "c1".into(),
            state: "claimed".into(),
            reason: None,
        });
        assert_eq!(
            serde_json::to_value(&state).expect("json"),
            json!({"type":"command.state","id":"c1","state":"claimed"})
        );
        let watch = Message::read(br#"{"type":"watch","threadId":"t","after":4,"extra":true}"#).expect("watch");
        assert_eq!(
            watch,
            Message::Watch(Watch {
                thread_id: "t".into(),
                after: Some(4)
            })
        );
        assert_eq!(
            Message::read(br#"{"type":"someday","x":1}"#).expect("unknown"),
            Message::Unknown
        );
        let hello = serde_json::to_value(Message::Hello(Hello {
            name: "Mac".into(),
            generation: 3,
            capabilities: vec!["start".into()],
            direct: vec![],
            server_time: "2026-12-04T10:00:00.000Z".into(),
            ..Hello::default()
        }))
        .expect("json");
        assert_eq!(hello["serverTime"], "2026-12-04T10:00:00.000Z");
        assert!(hello.get("directTls").is_none(), "no direct path, no directTls");
        let direct = vec![
            "ws://192.168.1.20:49200/v1/link".to_string(),
            "ws://[fd00::5]:49200/v1/link".to_string(),
            "ws://[fe80::5%25en0]:49200/v1/link".to_string(),
        ];
        let pin = "q83vEjRWeJCrze8SNFZ4kKvN7xI0VniQq83vEjRWeJA";
        let hello = serde_json::to_value(Message::Hello(Hello {
            name: "Mac".into(),
            generation: 3,
            capabilities: vec![],
            direct_tls: DirectTls::beside(pin, &direct),
            direct,
            server_time: "2026-12-04T10:00:00.000Z".into(),
            ..Hello::default()
        }))
        .expect("json");
        assert_eq!(
            hello,
            json!({
                "type": "hello",
                "name": "Mac",
                "generation": 3,
                "capabilities": [],
                "direct": [
                    "ws://192.168.1.20:49200/v1/link",
                    "ws://[fd00::5]:49200/v1/link",
                    "ws://[fe80::5%25en0]:49200/v1/link"
                ],
                "serverTime": "2026-12-04T10:00:00.000Z",
                "directTls": {
                    "cert": pin,
                    "urls": [
                        "wss://192.168.1.20:49200/v1/link",
                        "wss://[fd00::5]:49200/v1/link",
                        "wss://[fe80::5%25en0]:49200/v1/link"
                    ]
                }
            })
        );
        assert_eq!(DirectTls::beside(pin, &[]), None);
        let thread = serde_json::to_value(Message::Thread(Thread {
            thread_id: "t".into(),
            summary: serde_json::from_value(json!({"title":"A","lastSeq":3})).expect("map"),
        }))
        .expect("json");
        assert_eq!(thread, json!({"type":"thread","threadId":"t","title":"A","lastSeq":3}));
        assert_eq!(
            serde_json::to_value(Message::error(None, "auth_failed", None)).expect("json"),
            json!({"type":"error","code":"auth_failed"})
        );
        assert_eq!(
            serde_json::to_value(Message::watch_error("t", "unknown_thread", "No such session.")).expect("json"),
            json!({"type":"error","threadId":"t","code":"unknown_thread","message":"No such session."})
        );
    }
}
