//! The run's OpenCode server API (`opencode serve`'s `/api`), with the password the CLI chose, as HTTP Basic
//! authentication for the user `opencode`. Every path names ids that [`is_id`] checked.

use std::path::Path;
use std::time::Duration;

use base64::Engine as _;
use serde_json::Value;

/// How long a request to the server may take.
const REQUEST: Duration = Duration::from_secs(10);
/// Messages a page of the conversation holds.
const PAGE: usize = 100;

#[derive(Clone)]
pub struct Api {
    base: String,
    auth: String,
    http: reqwest::Client,
}

/// Whether `id` is one of OpenCode's ids of the kind `prefix` (`ses`, `per`, `frm`, `msg`): safe in a path.
pub fn is_id(id: &str, prefix: &str) -> bool {
    id.starts_with(prefix) && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl Api {
    pub fn new(url: &str, password: &str) -> Result<Api, String> {
        nexus_client::install_tls();
        // The server is on this computer: a proxy the person set must not carry its password.
        let http = reqwest::Client::builder()
            .no_proxy()
            .build()
            .map_err(|_| "OpenCode's server is not reachable".to_string())?;
        let token = base64::engine::general_purpose::STANDARD.encode(format!("opencode:{password}"));
        Ok(Api {
            base: url.trim_end_matches('/').to_string(),
            auth: format!("Basic {token}"),
            http,
        })
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.base))
            .header(reqwest::header::AUTHORIZATION, &self.auth)
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<Value, String> {
        let answered = async {
            let response = request
                .send()
                .await
                .map_err(|_| "OpenCode's server is not reachable".to_string())?;
            let status = response.status();
            let text = response
                .text()
                .await
                .map_err(|_| "OpenCode's server did not answer".to_string())?;
            let body = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
            if !status.is_success() {
                return Err(body
                    .get("message")
                    .and_then(Value::as_str)
                    .map_or_else(|| format!("OpenCode refused the request ({status})"), String::from));
            }
            Ok(body)
        };
        tokio::time::timeout(REQUEST, answered)
            .await
            .map_err(|_| "OpenCode's server did not answer in time".to_string())?
    }

    pub async fn get(&self, path: &str) -> Result<Value, String> {
        self.send(self.request(reqwest::Method::GET, path)).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        self.send(self.request(reqwest::Method::POST, path).json(&body)).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value, String> {
        self.send(self.request(reqwest::Method::DELETE, path)).await
    }

    /// The server's event stream (`/api/event`, server-sent events), open until the server ends it.
    pub async fn events(&self) -> Result<reqwest::Response, String> {
        let response = tokio::time::timeout(
            REQUEST,
            self.request(reqwest::Method::GET, "/api/event")
                .header(reqwest::header::ACCEPT, "text/event-stream")
                .send(),
        )
        .await
        .map_err(|_| "OpenCode's server did not answer in time".to_string())?
        .map_err(|_| "OpenCode's server is not reachable".to_string())?;
        if !response.status().is_success() {
            return Err(format!("OpenCode refused its event stream ({})", response.status()));
        }
        Ok(response)
    }

    /// The session's messages after the message `last`, oldest first: every message when `last` is None. The pages
    /// come newest first, so a read stops at the page that holds `last`.
    pub async fn messages_after(&self, session: &str, last: Option<&str>) -> Result<Vec<Value>, String> {
        if !is_id(session, "ses") {
            return Err("not an OpenCode session".into());
        }
        let mut newer = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut path = format!("/api/session/{session}/message?limit={PAGE}");
            if let Some(cursor) = &cursor {
                path.push_str("&cursor=");
                path.push_str(cursor);
            }
            let page = self.get(&path).await?;
            let messages = page.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
            if messages.is_empty() {
                break;
            }
            for message in messages {
                if last.is_some() && message.get("id").and_then(Value::as_str) == last {
                    newer.reverse();
                    return Ok(newer);
                }
                newer.push(message);
            }
            let next = page
                .pointer("/cursor/next")
                .and_then(Value::as_str)
                .filter(|next| next.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .map(String::from);
            if next.is_none() || next == cursor {
                break;
            }
            cursor = next;
        }
        if last.is_some() {
            return Err("OpenCode's conversation no longer holds the messages already synced".into());
        }
        newer.reverse();
        Ok(newer)
    }

    /// The newest session in `directory`: the one `opencode --continue` there continues.
    pub async fn latest_session(&self, directory: &Path) -> Option<String> {
        let directory =
            url::form_urlencoded::byte_serialize(directory.to_string_lossy().as_bytes()).collect::<String>();
        let sessions = self
            .get(&format!("/api/session?limit=1&directory={directory}"))
            .await
            .ok()?;
        sessions
            .pointer("/data/0/id")
            .and_then(Value::as_str)
            .filter(|id| is_id(id, "ses"))
            .map(String::from)
    }
}
