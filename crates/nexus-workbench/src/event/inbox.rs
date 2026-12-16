//! The wire types of a session's agent inbox (`linked::inbox`): how a message from another session relates to its
//! recipient, and how far it got. The recipient's log shows each message with `WbEvent::InboxSent`, its rewrites with
//! `WbEvent::InboxEdited`, and its changes of state with `WbEvent::InboxState`.

use serde::{Deserialize, Serialize};

use super::SessionAgent;

/// Who the sender is to the recipient. It picks the line said in front of the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InboxRelation {
    /// A session that neither started the recipient nor was started by it.
    Peer,
    /// The session that started the recipient.
    Parent,
    /// A session the recipient started.
    Child,
    /// Nexus's notice about a message the recipient sent (a bounce). It is nobody's request.
    Notice,
}

impl InboxRelation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Peer => "peer",
            Self::Parent => "parent",
            Self::Child => "child",
            Self::Notice => "notice",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "peer" => Self::Peer,
            "parent" => Self::Parent,
            "child" => Self::Child,
            "notice" => Self::Notice,
            _ => return None,
        })
    }
}

/// How far an inbox message got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InboxStatus {
    /// It waits for the recipient's next idle point. Its sender may still rewrite or cancel it.
    Pending,
    /// The recipient's agent has it: a `User` row carries it (`delivered_seq`).
    Delivered,
    /// The recipient's agent said it read it.
    Read,
    /// Its sender took it back before the agent had it.
    Cancelled,
    /// Nobody took it in time, or the recipient was archived (`reason`).
    Expired,
}

impl InboxStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Delivered => "delivered",
            Self::Read => "read",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "pending" => Self::Pending,
            "delivered" => Self::Delivered,
            "read" => Self::Read,
            "cancelled" => Self::Cancelled,
            "expired" => Self::Expired,
            _ => return None,
        })
    }
}

/// The agent an `InboxSent` event names. One this build does not know reads as None: the message still shows.
pub(super) fn known_agent<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<SessionAgent>, D::Error> {
    let agent = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(agent.and_then(|agent| serde_json::from_value(agent).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::WbEvent;

    #[test]
    fn a_message_reads_with_a_known_an_unknown_and_no_agent() {
        let read = |agent: Option<&str>| {
            let mut sent = serde_json::json!({
                "kind": "inboxSent", "inboxId": 1, "relation": "peer", "text": "Check this", "at": 1,
                "from": { "kind": "session", "threadId": "t_a", "title": "Lead" }
            });
            if let Some(agent) = agent {
                sent["agent"] = agent.into();
            }
            match serde_json::from_value(sent).expect("the message reads") {
                WbEvent::InboxSent { agent, .. } => agent,
                other => panic!("not a message: {other:?}"),
            }
        };
        assert_eq!(read(Some("codex")), Some(SessionAgent::Codex));
        assert_eq!(read(Some("from-a-newer-build")), None);
        assert_eq!(read(None), None, "an older workbench logged it");
    }

    #[test]
    fn names_round_trip() {
        for relation in [
            InboxRelation::Peer,
            InboxRelation::Parent,
            InboxRelation::Child,
            InboxRelation::Notice,
        ] {
            assert_eq!(InboxRelation::parse(relation.as_str()), Some(relation));
            assert_eq!(
                serde_json::to_value(relation).expect("json"),
                serde_json::json!(relation.as_str())
            );
        }
        for status in [
            InboxStatus::Pending,
            InboxStatus::Delivered,
            InboxStatus::Read,
            InboxStatus::Cancelled,
            InboxStatus::Expired,
        ] {
            assert_eq!(InboxStatus::parse(status.as_str()), Some(status));
            assert_eq!(
                serde_json::to_value(status).expect("json"),
                serde_json::json!(status.as_str())
            );
        }
        assert_eq!(InboxStatus::parse("queued"), None);
    }
}
