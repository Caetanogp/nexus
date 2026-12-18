//! A client for a Vercel Board server's HTTP API, as `packages/board/docs/04-reference/03-http.md` in
//! [vercel/board](https://github.com/vercel/board) describes it: channels and threads, posts, edits, deletes,
//! reactions, files, and the live event feed over SSE.
//!
//! The caller gives the board's URL (its mount, such as `https://example.com/api/board`) and the bearer token to
//! send. The token goes in the `Authorization` header only: never in a URL, an error or [`fmt::Debug`].

use std::fmt;
use std::time::Duration;

use futures::Stream;
use reqwest::header::{CONTENT_TYPE, HeaderValue};
use reqwest::{Method, RequestBuilder, Response, Url};
use serde::Serialize;
use serde::de::{DeserializeOwned, IgnoredAny};

mod conversations;
mod error;
mod events;
mod slack;
mod slack_link;
mod sse;
mod thread_sessions;
mod types;

pub use conversations::{DirectMessage, SearchResults, SlackMatch, SlackResults};
pub use error::{ApiError, Error};
pub use slack::{SlackChannel, SlackChannels};
pub use slack_link::{SlackAttempt, SlackLink};
pub use thread_sessions::{ThreadSession, ThreadTarget};
pub use types::{
    Actor, Attachment, Author, Channel, ChannelPage, Event, File, Message, NewMessage, Place, Thread, ThreadPage,
    ThreadSummary,
};

use error::transport;

pub type Result<T> = std::result::Result<T, Error>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest wait for the next bytes of an answer. The event feed pings every 15 s, so this also ends a feed whose
/// connection died without closing.
const READ_TIMEOUT: Duration = Duration::from_secs(45);

/// One board, signed in with one token. Cheap to clone: clones share the connection pool.
#[derive(Clone)]
pub struct Board {
    http: reqwest::Client,
    base: Url,
    token: String,
}

impl fmt::Debug for Board {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Board")
            .field("base", &self.base.as_str())
            .finish_non_exhaustive()
    }
}

impl Board {
    pub fn new(base_url: &str, token: impl Into<String>) -> Result<Board> {
        install_tls();
        let base = Url::parse(base_url).map_err(|error| Error::Transport(format!("{base_url} is no URL: {error}")))?;
        if base.cannot_be_a_base() {
            return Err(Error::Transport(format!("{base_url} is no board URL")));
        }
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .build()
            .map_err(transport)?;
        Ok(Board {
            http,
            base,
            token: token.into(),
        })
    }

    /// A page of channels: those whose path starts with `prefix`, after a page's `next`.
    pub async fn channels(&self, prefix: Option<&str>, after: Option<&str>) -> Result<ChannelPage> {
        self.get(self.url(&["channels"], &[("prefix", prefix), ("after", after)]))
            .await
    }

    /// Ensure a channel exists without posting. The flag is false for an existing path.
    pub async fn create_channel(&self, path: &str) -> Result<(Channel, bool)> {
        #[derive(serde::Deserialize)]
        struct Created {
            channel: Channel,
            created: bool,
        }
        let result: Created = self.send(&["channels"], &serde_json::json!({ "path": path })).await?;
        Ok((result.channel, result.created))
    }

    /// A page of a channel's threads, latest activity last: the latest `limit` (50 by default), or with `before`
    /// (a page's `older`), the ones before that page.
    pub async fn threads(&self, channel: &str, before: Option<&str>, limit: Option<u32>) -> Result<ThreadPage> {
        let limit = limit.map(|limit| limit.to_string());
        let query = [
            ("channel", Some(channel)),
            ("before", before),
            ("limit", limit.as_deref()),
        ];
        self.get(self.url(&["threads"], &query)).await
    }

    /// The thread around any of its messages: its root and its newest `limit` replies, or with `after`, the replies
    /// after that one.
    pub async fn thread(&self, id: &str, after: Option<&str>, limit: Option<u32>) -> Result<Thread> {
        let limit = limit.map(|limit| limit.to_string());
        self.get(self.url(&["messages", id], &[("after", after), ("limit", limit.as_deref())]))
            .await
    }

    /// Posts a new thread or a reply, and answers it as the board stored it.
    pub async fn post(&self, message: &NewMessage) -> Result<Message> {
        #[derive(serde::Deserialize)]
        struct Posted {
            message: Message,
        }
        let posted: Posted = self.send(&["messages"], message).await?;
        Ok(posted.message)
    }

    /// Changes a message's text. With `revision` (the message's, as read), only if no one changed it since: else
    /// [`Error::Conflict`] with code `revision_conflict`, and nothing changes.
    pub async fn edit(&self, id: &str, text: &str, revision: Option<u64>) -> Result<()> {
        #[derive(Serialize)]
        struct Edit<'a> {
            text: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            revision: Option<u64>,
        }
        let _: IgnoredAny = self.send(&["messages", id, "edit"], &Edit { text, revision }).await?;
        Ok(())
    }

    /// Deletes a message, leaving a tombstone. `revision` as for [`Board::edit`].
    pub async fn delete(&self, id: &str, revision: Option<u64>) -> Result<()> {
        #[derive(Serialize)]
        struct Delete {
            #[serde(skip_serializing_if = "Option::is_none")]
            revision: Option<u64>,
        }
        let _: IgnoredAny = self.send(&["messages", id, "delete"], &Delete { revision }).await?;
        Ok(())
    }

    /// Adds the caller's reaction. `emoji` is a short name: `eyes`, `thumbs_up`.
    pub async fn react(&self, id: &str, emoji: &str) -> Result<()> {
        self.reaction(id, emoji, false).await
    }

    /// Takes the caller's reaction back.
    pub async fn unreact(&self, id: &str, emoji: &str) -> Result<()> {
        self.reaction(id, emoji, true).await
    }

    async fn reaction(&self, id: &str, emoji: &str, remove: bool) -> Result<()> {
        #[derive(Serialize)]
        struct React<'a> {
            emoji: &'a str,
            #[serde(skip_serializing_if = "std::ops::Not::not")]
            remove: bool,
        }
        let _: IgnoredAny = self
            .send(&["messages", id, "reactions"], &React { emoji, remove })
            .await?;
        Ok(())
    }

    /// Uploads one file of up to 4 MB; a post carries it by the answer's `id`.
    // ponytail: no direct uploads (`/attachments/uploads`, up to 100 MB): add them for a board that signs storage URLs.
    pub async fn upload(&self, name: &str, content_type: &str, bytes: Vec<u8>) -> Result<Attachment> {
        #[derive(serde::Deserialize)]
        struct Uploaded {
            attachment: Attachment,
        }
        let request = self
            .request(Method::POST, self.url(&["attachments"], &[]))
            .header(CONTENT_TYPE, content_type)
            .header("x-board-filename", encode_uri_component(name))
            .body(bytes);
        let uploaded: Uploaded = self.answer(request).await?.json().await.map_err(transport)?;
        Ok(uploaded.attachment)
    }

    /// A file a message carries, by its attachment ID.
    pub async fn download(&self, id: &str) -> Result<File> {
        let response = self
            .answer(self.request(Method::GET, self.url(&["attachments", id], &[])))
            .await?;
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_string();
        let bytes = response.bytes().await.map_err(transport)?.to_vec();
        Ok(File { content_type, bytes })
    }

    /// Board events as they happen, in `channel` (`www/` for it and the channels under it) or everywhere, from
    /// `cursor` (an event's) or from now. It never ends on its own: an error the board would repeat (a 4xx, or 501)
    /// is its last item, and any other error is an item after which it reconnects.
    pub fn events(
        &self,
        channel: Option<&str>,
        cursor: Option<String>,
    ) -> impl Stream<Item = Result<Event>> + Send + use<> {
        events::Feed::new(self.clone(), self.url(&["events"], &[("channel", channel)]), cursor).into_stream()
    }

    /// `path`'s segments under the board's URL, each URL-encoded, and the query's pairs that have a value.
    fn url(&self, path: &[&str], query: &[(&str, Option<&str>)]) -> Url {
        let mut url = self.base.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.pop_if_empty().extend(path);
        }
        let pairs: Vec<(&str, &str)> = query
            .iter()
            .filter_map(|(key, value)| value.map(|value| (*key, value)))
            .collect();
        if !pairs.is_empty() {
            url.query_pairs_mut().extend_pairs(pairs);
        }
        url
    }

    fn request(&self, method: Method, url: Url) -> RequestBuilder {
        self.http.request(method, url).bearer_auth(&self.token)
    }

    /// The answer to `request`, or the error it is.
    async fn answer(&self, request: RequestBuilder) -> Result<Response> {
        let response = request.send().await.map_err(transport)?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status().as_u16();
        let body = response.bytes().await.unwrap_or_default();
        Err(Error::from_answer(status, &body))
    }

    async fn get<T: DeserializeOwned>(&self, url: Url) -> Result<T> {
        let response = self.answer(self.request(Method::GET, url)).await?;
        response.json().await.map_err(transport)
    }

    /// POSTs `body` as JSON to `path`.
    async fn send<T: DeserializeOwned>(&self, path: &[&str], body: &impl Serialize) -> Result<T> {
        let request = self.request(Method::POST, self.url(path, &[])).json(body);
        self.answer(request).await?.json().await.map_err(transport)
    }
}

/// JavaScript's `encodeURIComponent`, which the board reverses for `x-board-filename`.
fn encode_uri_component(text: &str) -> HeaderValue {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    // Only ASCII letters, digits, `%` and marks: always a valid header value.
    HeaderValue::from_str(&encoded).unwrap_or(HeaderValue::from_static("file"))
}

/// rustls' aws-lc-rs provider for the process, once, before the first client: reqwest is built with
/// `rustls-no-provider`, which has none of its own. The same call as nexus-client's `install_tls`; whichever runs
/// first wins and the other is a no-op.
fn install_tls() {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
}

#[cfg(test)]
mod board_tests;
#[cfg(test)]
mod events_tests;
#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod test_server;
