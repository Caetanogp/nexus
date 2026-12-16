//! Optional private conversations and workspace search on a self-hosted Board.
use crate::{Board, Error, Message, Result};
use reqwest::Url;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct DirectMessage {
    pub path: String,
    pub members: Vec<String>,
    pub synced: bool,
    pub note: Option<String>,
}

#[derive(Deserialize)]
pub struct SearchResults {
    pub messages: Vec<Message>,
    pub slack: Option<SlackResults>,
}

#[derive(Deserialize)]
pub struct SlackResults {
    pub matches: Vec<SlackMatch>,
    pub error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlackMatch {
    pub channel_id: String,
    pub channel_name: Option<String>,
    pub text: String,
    permalink: String,
}

impl SlackMatch {
    /// Open only Slack archive links. A result cannot launch a local application.
    pub fn archive_url(&self) -> Option<String> {
        self.archive_under(".slack.com")
    }

    fn archive_under(&self, suffix: &str) -> Option<String> {
        let url = Url::parse(&self.permalink).ok()?;
        (url.scheme() == "https"
            && url
                .host_str()?
                .strip_suffix(suffix)
                .is_some_and(|team| !team.is_empty() && team.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && url.path().starts_with("/archives/"))
        .then(|| url.to_string())
    }
}

impl Board {
    /// The caller's private conversations. A server with only ordinary channels may answer 404.
    pub async fn direct_messages(&self) -> Result<Vec<DirectMessage>> {
        #[derive(Deserialize)]
        struct Rooms {
            dms: Vec<DirectMessage>,
        }
        let rooms: Rooms = self.get(self.url(&["dms"], &[])).await?;
        Ok(rooms.dms)
    }

    /// Ask for a conversation with one or two other people. The server adds the caller.
    pub async fn open_direct_message(&self, members: &[String]) -> Result<DirectMessage> {
        self.send(&["dms"], &serde_json::json!({ "members": members })).await
    }

    /// Submit the complete query once. A transport error must not copy its URL into a diagnostic.
    pub async fn search(&self, query: &str) -> Result<SearchResults> {
        self.get(self.url(&["search"], &[("q", Some(query))]))
            .await
            .map_err(|error| match error {
                Error::Transport(_) => Error::Transport("Could not search messages. Try again.".into()),
                other => other,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::{Answer, Server};
    use serde_json::json;

    #[tokio::test]
    async fn private_conversations_use_the_current_member_and_search_escapes_the_query() {
        let conversation = json!({"path": "dm/abc", "members": ["a", "b"], "synced": false, "note": "Local"});
        let server = Server::start(vec![
            Answer::json(200, json!({"dms": [conversation]})),
            Answer::json(200, conversation),
            Answer::json(200, json!({"messages": []})),
            Answer::json(200, json!({"malformed": true})),
        ])
        .await;
        let board = Board::new(&server.url, "test").expect("test board");
        let dms = board.direct_messages().await.expect("private list");
        let room = board.open_direct_message(&["b".into()]).await.expect("open");
        assert_eq!(dms, [room]);
        let result = board.search("notes + Q&A").await.expect("search");
        assert!(result.messages.is_empty() && result.slack.is_none());
        let Err(e) = board.search("sensitive").await else {
            panic!("malformed result")
        };
        assert!(!e.to_string().contains("sensitive"));
        let requests = server.requests();
        assert_eq!(requests[0].target, "/api/board/dms");
        assert_eq!(requests[1].method, "POST");
        assert_eq!(requests[1].json(), json!({"members": ["b"]}));
        assert_eq!(requests[2].target, "/api/board/search?q=notes+%2B+Q%26A");
        assert!(
            requests
                .iter()
                .all(|r| r.header("authorization") == Some("Bearer test"))
        );
    }

    #[test]
    fn history_links_stay_on_the_archive_domain() {
        let link = |raw: &str| {
            SlackMatch {
                channel_id: "id".into(),
                channel_name: None,
                text: String::new(),
                permalink: raw.into(),
            }
            .archive_under(".example.org")
        };
        assert!(link("https://team.example.org/archives/room/post").is_some());
        for raw in [
            "file:///private",
            "https://example.org.example/archives/room",
            "https://example.org/archives/room",
            "http://team.example.org/archives/room",
            "https://team.example.org/go",
            "https://a@workspace.example.org/archives/room",
            "https://team.example.org:8443/archives/room",
        ] {
            assert!(link(raw).is_none());
        }
    }
}
