//! Gateway's rate limit against a stand-in Gateway: a 429 waits its `Retry-After` and is sent again, every client of the
//! credential holds meanwhile, and the organization's settings are read once for all of them.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use nexus_client::{Client, ClientOptions, Error};
use serde_json::json;

#[derive(Clone, Default)]
struct Calls {
    /// Every call that reached the stand-in, by route.
    limited: Arc<AtomicUsize>,
    writes: Arc<AtomicUsize>,
    always: Arc<AtomicUsize>,
    settings: Arc<AtomicUsize>,
    other: Arc<AtomicUsize>,
    /// When each call to `/v1/other` arrived.
    other_at: Arc<std::sync::Mutex<Vec<Instant>>>,
}

/// Gateway's refusal of a call over the limit, as it writes it.
fn refused(retry_after: &str) -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        [
            ("retry-after", retry_after),
            ("ratelimit-limit", "600"),
            ("ratelimit-remaining", "0"),
            ("ratelimit-reset", retry_after),
        ],
        axum::Json(json!({ "error": {
            "message": "more than 600 requests a minute; slow down",
            "type": "rate_limit_error",
            "code": "rate_limited",
        }})),
    )
        .into_response()
}

async fn serve() -> (String, Calls) {
    let calls = Calls::default();
    let app = Router::new()
        // The first call is refused for a second, then the window starts over.
        .route(
            "/v1/limited",
            get(|State(calls): State<Calls>| async move {
                match calls.limited.fetch_add(1, Ordering::SeqCst) {
                    0 => refused("1"),
                    _ => axum::Json(json!({ "ok": true })).into_response(),
                }
            }),
        )
        .route(
            "/v1/write",
            post(|State(calls): State<Calls>| async move {
                match calls.writes.fetch_add(1, Ordering::SeqCst) {
                    0 => refused("1"),
                    _ => axum::Json(json!({ "saved": true })).into_response(),
                }
            }),
        )
        .route(
            "/v1/always",
            get(|State(calls): State<Calls>| async move {
                calls.always.fetch_add(1, Ordering::SeqCst);
                refused("1")
            }),
        )
        .route(
            "/v1/other",
            get(|State(calls): State<Calls>| async move {
                calls.other.fetch_add(1, Ordering::SeqCst);
                calls.other_at.lock().expect("times").push(Instant::now());
                axum::Json(json!({ "ok": true }))
            }),
        )
        .route(
            "/v1/orgs/settings",
            get(|State(calls): State<Calls>| async move {
                calls.settings.fetch_add(1, Ordering::SeqCst);
                axum::Json(json!({ "sessionContent": "user", "agentSubscriptions": true }))
            })
            .put(|State(calls): State<Calls>| async move {
                let _ = calls;
                axum::Json(json!({ "sessionContent": "user", "agentSubscriptions": false }))
            }),
        )
        .with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    nexus_task::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    (url, calls)
}

fn client(url: &str, key: &str) -> Client {
    Client::new(ClientOptions {
        api_key: Some(key.into()),
        ..ClientOptions::new(url)
    })
}

#[tokio::test]
async fn a_429_waits_its_retry_after_then_the_call_goes_through() {
    let (url, calls) = serve().await;
    let client = client(&url, "nx_wait");
    let started = Instant::now();
    let answer = client.get("/v1/limited").await.expect("answered after the wait");
    assert_eq!(answer["ok"], true);
    assert_eq!(calls.limited.load(Ordering::SeqCst), 2, "refused once, then sent again");
    assert!(
        started.elapsed() >= Duration::from_millis(950),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_refused_write_is_sent_again_after_the_wait() {
    let (url, calls) = serve().await;
    let client = client(&url, "nx_write");
    let answer = client.post("/v1/write", json!({})).await.expect("saved");
    assert_eq!(answer["saved"], true);
    assert_eq!(calls.writes.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn other_clients_of_the_credential_hold_until_the_window_starts_over() {
    let (url, calls) = serve().await;
    let first = client(&url, "nx_shared");
    // Another window or loop of the same app, with its own client of the same credential.
    let second = client(&url, "nx_shared");
    let refused = nexus_task::spawn(async move { first.get("/v1/limited").await });
    while calls.limited.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let refused_at = Instant::now();
    second.get("/v1/other").await.expect("other read");
    refused.await.expect("task").expect("answered after the wait");
    let other_at = calls.other_at.lock().expect("times")[0];
    assert!(
        other_at.duration_since(refused_at) >= Duration::from_millis(900),
        "the second client waited for the window: {:?}",
        other_at.duration_since(refused_at)
    );
    // Another credential has its own window.
    let third = client(&url, "nx_other_key");
    let started = Instant::now();
    third.get("/v1/other").await.expect("not held");
    assert!(started.elapsed() < Duration::from_millis(500));
}

#[tokio::test]
async fn a_call_still_refused_after_two_waits_fails_as_rate_limited() {
    let (url, calls) = serve().await;
    let client = client(&url, "nx_always");
    let error = client.get("/v1/always").await.expect_err("still refused");
    assert!(matches!(&error, Error::Core(core) if core.status == 429), "{error:?}");
    assert_eq!(calls.always.load(Ordering::SeqCst), 3, "sent, then twice more");
    // Without retries, a 429 is answered at once, and still holds the next call.
    let once = Client::new(ClientOptions {
        api_key: Some("nx_once".into()),
        retry: false,
        ..ClientOptions::new(&url)
    });
    let before = calls.always.load(Ordering::SeqCst);
    once.get("/v1/always").await.expect_err("refused");
    assert_eq!(calls.always.load(Ordering::SeqCst), before + 1);
}

/// A stand-in Gateway that refuses the start check and the session key mint every time, counting the calls.
async fn serve_over_the_limit() -> (String, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let settings = Arc::new(AtomicUsize::new(0));
    let mints = Arc::new(AtomicUsize::new(0));
    let (s, m) = (settings.clone(), mints.clone());
    let app = Router::new()
        .route(
            "/v1/orgs/settings",
            get(move || async move {
                s.fetch_add(1, Ordering::SeqCst);
                refused("1")
            }),
        )
        .route(
            "/v1/agents/sessions/ags_1/token",
            post(move || async move {
                m.fetch_add(1, Ordering::SeqCst);
                refused("1")
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    nexus_task::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    (url, settings, mints)
}

#[tokio::test]
async fn a_start_check_over_the_limit_waits_three_tries_then_says_when_to_try_again() {
    let (url, settings, _) = serve_over_the_limit().await;
    let client = client(&url, "nx_start_check");
    let started = Instant::now();
    let error = nexus_client::agent_setup::subscriptions_allowed(&client)
        .await
        .expect_err("still over the limit");
    assert_eq!(settings.load(Ordering::SeqCst), 3, "sent, then twice more");
    assert!(
        started.elapsed() >= Duration::from_millis(1_900),
        "{:?}",
        started.elapsed()
    );
    assert!(error.contains("600 requests a minute"), "{error}");
    assert!(error.ends_with("Try again in 1 second."), "{error}");
}

#[tokio::test]
async fn a_session_key_mint_over_the_limit_stops_the_launch() {
    use nexus_client::agent_routes::{AgentKey, Mint, agent_session_token, mint_result};
    let (url, _, mints) = serve_over_the_limit().await;
    let client = client(&url, "nx_mint");
    let answer = client.post(&agent_session_token("ags_1"), json!({})).await;
    let (mint, key) = mint_result(answer);
    assert_eq!(mints.load(Ordering::SeqCst), 3, "sent, then twice more");
    assert_eq!(key, AgentKey::None, "never the sign-in key");
    let Mint::Failed(message) = mint else {
        panic!("a 429 stops the launch: {mint:?}");
    };
    assert!(message.ends_with("Try again in 1 second."), "{message}");
}

#[tokio::test]
async fn the_settings_are_read_once_for_every_client_of_the_credential() {
    let (url, calls) = serve().await;
    let windows: Vec<Client> = (0..3).map(|_| client(&url, "nx_settings")).collect();
    for _ in 0..10 {
        for window in &windows {
            let settings = window.get("/v1/orgs/settings").await.expect("settings");
            assert_eq!(settings["sessionContent"], "user");
        }
    }
    assert_eq!(calls.settings.load(Ordering::SeqCst), 1);
    // A saved change is read fresh by every client.
    windows[0]
        .put("/v1/orgs/settings", json!({ "agentSubscriptions": false }))
        .await
        .expect("saved");
    windows[2].get("/v1/orgs/settings").await.expect("settings");
    windows[1].get("/v1/orgs/settings").await.expect("settings");
    assert_eq!(calls.settings.load(Ordering::SeqCst), 2);
}
