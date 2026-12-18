//! A fake `opencode serve` for tests: one session's messages, served newest first in pages of two, and every request it
//! took. It answers only the password it was given, as the real server does.

use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use serde_json::{Value, json};

use super::Api;

pub const PASSWORD: &str = "fake-password";
/// Messages a page holds, so a short conversation already spans pages.
const PAGE: usize = 2;

#[derive(Default)]
pub struct State {
    /// The session's messages, oldest first.
    pub messages: Vec<Value>,
    /// Each request but message reads: method, path with query, and JSON body.
    pub requests: Vec<(String, String, Value)>,
}

pub struct Fake {
    pub state: Arc<Mutex<State>>,
    pub api: Api,
}

impl Fake {
    pub async fn start() -> Fake {
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        let app = axum::Router::new().fallback(move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            let state = shared.clone();
            async move { answer(&state, &method, &uri, &headers, &body) }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        tokio::spawn(async move { axum::serve(listener, app).await });
        Fake {
            state,
            api: Api::new(&url, PASSWORD).expect("api"),
        }
    }

    pub fn push(&self, message: Value) {
        self.state.lock().expect("state").messages.push(message);
    }

    pub fn requests(&self) -> Vec<(String, String, Value)> {
        self.state.lock().expect("state").requests.clone()
    }
}

fn answer(state: &Mutex<State>, method: &Method, uri: &Uri, headers: &HeaderMap, body: &[u8]) -> (StatusCode, String) {
    use base64::Engine as _;
    let expected = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("opencode:{PASSWORD}"))
    );
    if headers.get("authorization").and_then(|value| value.to_str().ok()) != Some(expected.as_str()) {
        return (StatusCode::UNAUTHORIZED, json!({"message": "unauthorized"}).to_string());
    }
    let mut state = state.lock().expect("state");
    let path = uri.path();
    if *method == Method::GET && path.ends_with("/message") {
        // Newest first; the cursor is the index, from the newest, of the page's first message.
        let from: usize = uri
            .query()
            .unwrap_or_default()
            .split('&')
            .find_map(|pair| pair.strip_prefix("cursor="))
            .and_then(|cursor| cursor.parse().ok())
            .unwrap_or(0);
        let newest: Vec<&Value> = state.messages.iter().rev().collect();
        let page: Vec<Value> = newest.iter().skip(from).take(PAGE).map(|m| (*m).clone()).collect();
        let next = (from + PAGE < newest.len()).then(|| (from + PAGE).to_string());
        return (
            StatusCode::OK,
            json!({"data": page, "cursor": {"next": next}}).to_string(),
        );
    }
    let body = serde_json::from_slice(body).unwrap_or(Value::Null);
    let target = uri.path_and_query().map_or(path.to_string(), |p| p.to_string());
    state.requests.push((method.to_string(), target, body));
    (StatusCode::OK, json!({"data": []}).to_string())
}
