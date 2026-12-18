//! Optional Slack metadata on a self-hosted board.
use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{Board, Result};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlackChannels {
    pub team_id: String,
    pub channels: Vec<SlackChannel>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SlackChannel {
    pub id: String,
    pub name: String,
    pub path: String,
}

impl SlackChannels {
    pub fn history_url(&self, path: &str) -> Option<String> {
        let channel = self.channels.iter().find(|c| c.path == path)?;
        let valid = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric());
        (valid(&self.team_id) && valid(&channel.id)).then(|| {
            format!(
                "https://slack.com/app_redirect?channel={}&team={}",
                channel.id, self.team_id
            )
        })
    }
}

impl Board {
    pub async fn slack_channels(&self) -> Result<SlackChannels> {
        self.get(self.url(&["slack", "channels"], &[])).await
    }
    pub async fn slack_emoji(&self) -> Result<BTreeMap<String, String>> {
        #[derive(Deserialize)]
        struct Data {
            emoji: BTreeMap<String, String>,
        }
        let data: Data = self.get(self.url(&["slack", "emoji"], &[])).await?;
        Ok(data.emoji)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::{Answer, Server};
    use serde_json::json;

    #[tokio::test]
    async fn scoped_metadata_and_history_links() {
        let metadata = json!({
            "teamId": "T1",
            "channels": [
                {"id": "C1", "name": "dev", "path": "slack/c1"},
                {"id": "../evil", "name": "bad", "path": "other"}
            ]
        });
        let server = Server::start(vec![
            Answer::json(200, metadata),
            Answer::json(200, json!({"emoji": {"wave": "alias:hello"}})),
        ])
        .await;
        let board = Board::new(&server.url, "test").expect("test board");
        let channels = board.slack_channels().await.expect("channel list");
        assert_eq!(
            channels.history_url("slack/c1").as_deref(),
            Some("https://slack.com/app_redirect?channel=C1&team=T1")
        );
        assert!(channels.history_url("other").is_none());
        assert!(channels.history_url("native").is_none());
        assert_eq!(board.slack_emoji().await.expect("emoji list")["wave"], "alias:hello");
        let requests = server.requests();
        assert_eq!(requests[0].target, "/api/board/slack/channels");
        assert_eq!(requests[1].target, "/api/board/slack/emoji");
        assert!(
            requests
                .iter()
                .all(|r| r.header("authorization") == Some("Bearer test"))
        );
    }
}
