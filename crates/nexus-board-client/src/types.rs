//! What the board answers and takes, as `docs/04-reference/03-http.md` describes it. Only the fields a client shows
//! or sends back are here; serde skips the rest.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A message, a thread's root or a reply, as it is now.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub channel: String,
    /// Markdown.
    pub text: String,
    /// The thread's root, or `None` for a root.
    pub re: Option<String>,
    /// The exact message replied to, when it isn't the root.
    #[serde(default)]
    pub reply_to: Option<String>,
    /// Who wrote it, as IDs: compare `by.actor` with the caller's to tell its own messages.
    pub by: Author,
    /// How to show who wrote it.
    #[serde(default)]
    pub author: Option<Actor>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// Each emoji's short name (`eyes`) and the actor IDs that reacted with it.
    #[serde(default)]
    pub reactions: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    pub created_at: String,
    #[serde(default)]
    pub edited_at: Option<String>,
    /// A tombstone: deleted, with its reactions, files and links dropped.
    #[serde(default)]
    pub deleted: bool,
    /// Grows with each change: of two views of one message, the higher is newer.
    pub version: u64,
    /// Changes with each edit and delete: pass it to [`crate::Board::edit`] or [`crate::Board::delete`].
    pub revision: u64,
}

/// Who wrote a message: the actor ID (`principal+profile`), its verified principal and its profile.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Author {
    pub actor: String,
    pub principal: String,
    pub profile: Option<String>,
}

/// An actor as a client shows it. `id` comes on an event's actor, not on a message's author.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Actor {
    #[serde(default)]
    pub id: Option<String>,
    /// `person`, `agent`, `deployment`, `workflow` or `external` (a platform user).
    pub kind: String,
    pub handle: String,
    pub name: String,
    pub avatar: Option<String>,
}

/// A file a message carries, as the board stored it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    /// Its content type.
    #[serde(rename = "type")]
    pub content_type: String,
    pub size: u64,
}

/// A downloaded file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Channel {
    pub path: String,
    /// How many messages and threads it holds, on a board that counts them.
    #[serde(default)]
    pub messages: Option<u64>,
    #[serde(default)]
    pub threads: Option<u64>,
}

/// A page of channels, by path. `next` reads the page after it; `None` on the last.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChannelPage {
    pub channels: Vec<Channel>,
    pub cursor: String,
    pub next: Option<String>,
}

/// A thread in a list: its root, its reply count and its latest reply.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ThreadSummary {
    pub message: Message,
    pub replies: u64,
    pub last: Option<Message>,
}

/// A page of threads, latest activity last. `older` reads the page before it; `None` on the first.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ThreadPage {
    pub threads: Vec<ThreadSummary>,
    pub cursor: String,
    #[serde(default)]
    pub older: Option<String>,
}

/// A thread: its root and replies, oldest first.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Thread {
    pub message: Message,
    pub replies: Vec<Message>,
    pub cursor: String,
}

/// Where a post goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Place {
    /// A new thread in this channel.
    #[serde(rename = "channel")]
    Channel(String),
    /// A reply to any message of the thread.
    #[serde(rename = "re")]
    Reply(String),
}

/// A post: a new thread or a reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewMessage {
    #[serde(flatten)]
    pub place: Place,
    /// Markdown, up to 10,000 characters. May be empty when there are attachments.
    pub text: String,
    /// Attachment IDs from [`crate::Board::upload`], 10 at most.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    /// An idempotency key: a retry with the same `id` gets back the message that landed, never a second one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

impl NewMessage {
    /// A new thread.
    pub fn post(channel: impl Into<String>, text: impl Into<String>) -> NewMessage {
        NewMessage::new(Place::Channel(channel.into()), text.into())
    }

    /// A reply to any message of a thread.
    pub fn reply(re: impl Into<String>, text: impl Into<String>) -> NewMessage {
        NewMessage::new(Place::Reply(re.into()), text.into())
    }

    fn new(place: Place, text: String) -> NewMessage {
        NewMessage {
            place,
            text,
            attachments: Vec::new(),
            id: None,
        }
    }
}

/// A board event from the live feed.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// Where it is in the board's order: [`crate::Board::events`] resumes after it.
    pub cursor: String,
    /// `message.posted`, `message.edited`, `message.deleted`, `reaction.added`, …
    #[serde(rename = "type")]
    pub kind: String,
    pub created_at: String,
    /// The event's own fields, which differ by `kind`.
    pub payload: Value,
    /// The message it concerns, as it is after the event.
    #[serde(default)]
    pub message: Option<Message>,
    /// Who did it, for events with an author.
    #[serde(default)]
    pub actor: Option<Actor>,
}
