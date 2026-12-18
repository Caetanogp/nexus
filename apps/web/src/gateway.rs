//! Gateway from the browser. The page's own origin answers every call: nexus.inc rewrites `/v1/...` to Gateway and
//! mints the person's token at `POST /app/api/session` from their nexus.inc sign-in. Gateway sends no CORS headers,
//! so the app must be served from that origin (README.md).
//!
//! Paths match `nexus-client`'s `chat.rs`. A copy for now, until `nexus-client` builds for wasm.

use serde::Deserialize;
use serde_json::Value;

/// Gateway's chats.
pub const SESSIONS: &str = "/v1/chat/sessions";
/// The first 50 chats the sidebar lists, without the archived ones.
pub const RECENT: &str = "/v1/chat/sessions?limit=50&archived=exclude";
/// Where the signed-in app lives when this bundle is opened from its own host.
pub const NEXUS_ORIGIN: &str = "https://nexus.inc";
/// Where nexus.inc hands the signed-in person a Gateway token.
pub const SESSION_TOKEN: &str = "/app/api/session";

/// `POST /v1/chat/sessions/{id}/messages`.
pub fn messages(id: &str) -> String {
    format!("{SESSIONS}/{}/messages", encode(id))
}

/// `GET /v1/chat/sessions/{id}`.
pub fn session(id: &str) -> String {
    format!("{SESSIONS}/{}", encode(id))
}

/// A path segment, percent-encoded (RFC 3986 unreserved characters stay).
pub fn encode(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Who is signed in, from `POST /app/api/session`.
#[derive(Debug, Clone, Deserialize)]
pub struct Session {
    pub token: String,
    pub tenant: Tenant,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Tenant {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub slug: Option<String>,
}

/// One chat in the sidebar.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChatSummary {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChatList {
    pub sessions: Vec<ChatSummary>,
}

/// One stored message of a chat.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Message {
    pub role: String,
    #[serde(default)]
    pub content: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChatDetail {
    #[serde(flatten)]
    pub summary: ChatSummary,
    #[serde(default)]
    pub messages: Vec<Message>,
}

/// Why a call failed.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// No nexus.inc sign-in on this origin (or no session route: the app is not served by nexus.inc).
    SignedOut,
    /// Anything else, as a sentence.
    Other(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::SignedOut => f.write_str("Not signed in"),
            Failure::Other(message) => f.write_str(message),
        }
    }
}

/// Gateway's error message in an error body, else the status.
pub fn error_message(status: u16, body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .map(String::from)
        })
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| format!("Nexus Gateway answered {status}"))
}

#[cfg(target_family = "wasm")]
pub use browser::*;

#[cfg(target_family = "wasm")]
mod browser {
    use super::*;
    use js_sys::{Reflect, Uint8Array};
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{Headers, ReadableStreamDefaultReader, Request, RequestCredentials, RequestInit, Response};

    fn js_error(value: JsValue) -> Failure {
        Failure::Other(value.as_string().unwrap_or_else(|| format!("{value:?}")))
    }

    async fn send(
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<&Value>,
        accept: &str,
    ) -> Result<Response, Failure> {
        let headers = Headers::new().map_err(js_error)?;
        headers.set("accept", accept).map_err(js_error)?;
        headers
            .set("x-nexus-client", concat!("web-gpui/", env!("CARGO_PKG_VERSION")))
            .map_err(js_error)?;
        if let Some(token) = token {
            headers
                .set("authorization", &format!("Bearer {token}"))
                .map_err(js_error)?;
        }
        let init = RequestInit::new();
        init.set_method(method);
        init.set_credentials(RequestCredentials::SameOrigin);
        init.set_headers(&headers);
        if let Some(body) = body {
            headers.set("content-type", "application/json").map_err(js_error)?;
            init.set_body(&JsValue::from_str(&body.to_string()));
        }
        let request = Request::new_with_str_and_init(path, &init).map_err(js_error)?;
        let window = web_sys::window().ok_or_else(|| Failure::Other("no window".into()))?;
        let response = JsFuture::from(window.fetch_with_request(&request))
            .await
            .map_err(js_error)?;
        response.dyn_into::<Response>().map_err(js_error)
    }

    async fn text(response: &Response) -> String {
        match response.text() {
            Ok(promise) => JsFuture::from(promise)
                .await
                .ok()
                .and_then(|value| value.as_string())
                .unwrap_or_default(),
            Err(_) => String::new(),
        }
    }

    async fn json<T: serde::de::DeserializeOwned>(response: Response) -> Result<T, Failure> {
        let status = response.status();
        let body = text(&response).await;
        if status == 401 {
            return Err(Failure::SignedOut);
        }
        if !(200..300).contains(&status) {
            return Err(Failure::Other(error_message(status, &body)));
        }
        serde_json::from_str(&body).map_err(|error| Failure::Other(format!("unreadable answer ({error})")))
    }

    /// The signed-in person's Gateway token. `org` is the organization to open (its slug), else nexus.inc's choice.
    pub async fn sign_in(org: Option<&str>) -> Result<Session, Failure> {
        let body = match org {
            Some(org) => serde_json::json!({ "org": org }),
            None => serde_json::json!({}),
        };
        let response = send("POST", SESSION_TOKEN, None, Some(&body), "application/json").await?;
        // A static host without nexus.inc's routes answers 404 or 405; a signed-out visitor 401, 403 or a redirect.
        let html = response
            .headers()
            .get("content-type")
            .ok()
            .flatten()
            .is_some_and(|kind| kind.contains("text/html"));
        if html || matches!(response.status(), 401 | 403 | 404 | 405 | 501) {
            return Err(Failure::SignedOut);
        }
        json(response).await
    }

    pub async fn chats(token: &str) -> Result<Vec<ChatSummary>, Failure> {
        let list: ChatList = json(send("GET", RECENT, Some(token), None, "application/json").await?).await?;
        Ok(list.sessions)
    }

    pub async fn chat(token: &str, id: &str) -> Result<ChatDetail, Failure> {
        json(send("GET", &session(id), Some(token), None, "application/json").await?).await
    }

    pub async fn new_chat(token: &str) -> Result<ChatSummary, Failure> {
        json(
            send(
                "POST",
                SESSIONS,
                Some(token),
                Some(&serde_json::json!({})),
                "application/json",
            )
            .await?,
        )
        .await
    }

    /// An answer as it streams.
    pub struct Answer {
        reader: ReadableStreamDefaultReader,
    }

    impl Answer {
        /// The next bytes, or None at the end.
        pub async fn next(&mut self) -> Option<Result<Vec<u8>, Failure>> {
            let read = match JsFuture::from(self.reader.read()).await {
                Ok(read) => read,
                Err(error) => return Some(Err(js_error(error))),
            };
            let done = Reflect::get(&read, &JsValue::from_str("done"))
                .ok()?
                .as_bool()
                .unwrap_or(true);
            if done {
                return None;
            }
            let value = Reflect::get(&read, &JsValue::from_str("value")).ok()?;
            Some(Ok(Uint8Array::new(&value).to_vec()))
        }
    }

    /// Send `content` to chat `id` and read the answer as it streams.
    pub async fn send_message(token: &str, id: &str, content: &str) -> Result<Answer, Failure> {
        let body = serde_json::json!({ "content": content, "stream": true });
        let response = send("POST", &messages(id), Some(token), Some(&body), "text/event-stream").await?;
        let status = response.status();
        if status == 401 {
            return Err(Failure::SignedOut);
        }
        let streaming = response
            .headers()
            .get("content-type")
            .ok()
            .flatten()
            .is_some_and(|kind| kind.contains("text/event-stream"));
        if !(200..300).contains(&status) || !streaming {
            return Err(Failure::Other(error_message(status, &text(&response).await)));
        }
        let body = response
            .body()
            .ok_or_else(|| Failure::Other("the answer had no body".into()))?;
        let reader = body
            .get_reader()
            .dyn_into::<ReadableStreamDefaultReader>()
            .map_err(|error| js_error(error.into()))?;
        Ok(Answer { reader })
    }

    /// The query parameter `name` of this page's address.
    pub fn query(name: &str) -> Option<String> {
        let search = web_sys::window()?.location().search().ok()?;
        web_sys::UrlSearchParams::new_with_str(&search)
            .ok()?
            .get(name)
            .filter(|value| !value.is_empty())
    }

    /// Go to `path`, a nexus.inc page (sign-in and sign-out belong to nexus.inc). Served under nexus.inc's `/app/`
    /// the path stays on this origin; anywhere else (the standalone preview link) it goes to nexus.inc.
    pub fn go(path: &str) {
        let Some(window) = web_sys::window() else { return };
        let here = window.location().pathname().unwrap_or_default();
        let target = if here.starts_with("/app/") {
            path.to_owned()
        } else {
            format!("{NEXUS_ORIGIN}{path}")
        };
        let _ = window.location().assign(&target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_ids_as_nexus_client_does() {
        assert_eq!(messages("cs_1/2 3"), "/v1/chat/sessions/cs_1%2F2%203/messages");
        assert_eq!(session("cs_abc"), "/v1/chat/sessions/cs_abc");
    }

    #[test]
    fn reads_gateway_errors() {
        assert_eq!(
            error_message(402, r#"{"error":{"message":"Budget reached"}}"#),
            "Budget reached"
        );
        assert_eq!(error_message(500, "oops"), "Nexus Gateway answered 500");
    }

    #[test]
    fn reads_a_chat() {
        let detail: ChatDetail = serde_json::from_str(
            r#"{"id":"cs_1","title":"Plans","updatedAt":"2026-12-18T10:00:00Z","messages":[{"role":"user","content":"hi","status":"complete"}]}"#,
        )
        .expect("a chat parses");
        assert_eq!(detail.summary.title, "Plans");
        assert_eq!(
            detail.messages,
            vec![Message {
                role: "user".into(),
                content: "hi".into()
            }]
        );
    }
}
