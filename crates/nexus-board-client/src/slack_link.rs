//! The service holds both delegated tokens. Desktop only needs an opaque, short-lived attempt.
use crate::{Board, Error, Result, transport};
use reqwest::{Method, StatusCode, Url};
use serde::Deserialize;
use serde_json::json;

const LINK: &[&str] = &["slack", "link"];

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SlackLink {
    pub linked: bool,
    #[serde(default)]
    pub unlinking: bool,
    pub slack_user_id: Option<String>,
}

/// Keep both the state in the browser URL and the completion handle out of logs.
pub struct SlackAttempt {
    url: Url,
    attempt: String,
}

impl SlackAttempt {
    pub fn authorize_url(&self) -> &str {
        self.url.as_str()
    }
}

impl Board {
    pub async fn slack_link(&self) -> Result<SlackLink> {
        self.get(self.url(LINK, &[])).await
    }

    /// Call only when the person has explicitly agreed to delegate session access.
    pub async fn start_slack_link_with_session_access(&self) -> Result<SlackAttempt> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Started {
            authorize_url: String,
            attempt: String,
        }
        let reply: Started = self
            .send(&["slack", "link", "start"], &json!({"allowSessions": true}))
            .await?;
        let url = Url::parse(&reply.authorize_url)
            .ok()
            .filter(|url| {
                url.scheme() == "https"
                    && url.host_str() == Some("slack.com")
                    && url.port().is_none()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.path() == "/oauth/v2/authorize"
                    && url.fragment().is_none()
                    && !reply.attempt.is_empty()
            })
            .ok_or_else(|| Error::Transport("Invalid Slack authorization response".into()))?;
        Ok(SlackAttempt {
            url,
            attempt: reply.attempt,
        })
    }

    /// A pending browser step returns HTTP 202. Do not create a new attempt while waiting.
    pub async fn complete_slack_link(&self, attempt: &SlackAttempt) -> Result<Option<SlackLink>> {
        let request = self
            .request(Method::POST, self.url(&["slack", "link", "complete"], &[]))
            .json(&json!({"attempt": attempt.attempt}));
        let response = self.answer(request).await?;
        match response.status() {
            StatusCode::ACCEPTED => Ok(None),
            StatusCode::OK => response.json().await.map(Some).map_err(transport),
            _ => Err(Error::Transport("Unexpected Slack completion status".into())),
        }
    }

    pub async fn disconnect_slack(&self) -> Result<SlackLink> {
        self.answer(self.request(Method::DELETE, self.url(LINK, &[])))
            .await?
            .json()
            .await
            .map_err(transport)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::{Answer, Server};

    #[tokio::test]
    async fn links_and_revokes_on_the_same_board() -> Result<()> {
        let url = "https://slack.com/oauth/v2/authorize?state=example";
        let server = Server::start(vec![
            Answer::json(200, json!({"linked":false, "unlinking":true})),
            Answer::json(200, json!({"authorizeUrl":url,"attempt":"handle"})),
            Answer::json(202, json!({"pending":true})),
            Answer::json(200, json!({"linked":true,"slackUserId":"U1"})),
            Answer::json(200, json!({"linked":false})),
        ])
        .await;
        let board = Board::new(&server.url, "person")?;
        assert!(board.slack_link().await?.unlinking);
        let attempt = board.start_slack_link_with_session_access().await?;
        assert_eq!(attempt.authorize_url(), url);
        assert!(board.complete_slack_link(&attempt).await?.is_none());
        let linked = board.complete_slack_link(&attempt).await?.expect("completed");
        assert!(linked.linked);
        assert_eq!(linked.slack_user_id.as_deref(), Some("U1"));
        assert!(!board.disconnect_slack().await?.linked);
        let requests = server.requests();
        assert!(
            requests
                .iter()
                .all(|r| r.header("authorization") == Some("Bearer person"))
        );
        assert_eq!(requests[0].target, "/api/board/slack/link");
        assert_eq!(requests[1].target, "/api/board/slack/link/start");
        assert_eq!(requests[1].json(), json!({"allowSessions":true}));
        for r in &requests[2..4] {
            assert_eq!(r.target, "/api/board/slack/link/complete");
            assert_eq!(r.json(), json!({"attempt":"handle"}));
        }
        assert_eq!(requests[4].method, "DELETE");
        assert_eq!(requests[4].target, requests[0].target);
        Ok(())
    }

    #[tokio::test]
    async fn rejects_untrusted_browser_destinations() -> Result<()> {
        for url in [
            "file:///tmp/login",
            "https://slack.com@example.org/oauth/v2/authorize",
            "https://slack.com/other",
        ] {
            let server = Server::start(vec![Answer::json(200, json!({"authorizeUrl":url,"attempt":"handle"}))]).await;
            let board = Board::new(&server.url, "person")?;
            assert!(board.start_slack_link_with_session_access().await.is_err());
        }
        Ok(())
    }
}
