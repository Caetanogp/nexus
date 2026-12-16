//! The owner key a cloud machine's subsessions use: which answer grants it, how long it is held, and that a cloud
//! subsession starts on it, not on the machine's token.

use std::sync::Arc;

use nexus_client::sessions::StartedBy;
use nexus_client::{Client, ClientOptions, CoreError};
use nexus_workbench::Host as _;
use nexus_workbench::event::PermissionMode;
use nexus_workbench::linked::cloud::CloudStart;
use nexus_workbench::process::Shell;
use nexus_workbench::provider::LocalProvidersOptIn;
use serde_json::{Value, json};

use super::*;
use crate::gateway::HeadlessHost;
use crate::server::Hub;
use crate::test_http::{authorization, gateway_replies_heads, route_of};

const SESSION: &str = "cs_0123456789abcdef0123456789abcdef01234567";
const CHILD: &str = "cs_abcabcabcabcabcabcabcabcabcabcabcabcabca";
const OWNER_KEY: &str = "nxa_owner_key_for_the_session";
const MINT: &str = "POST /v1/agents/tools-token";
const START: &str = "POST /v1/sessions";

fn granted() -> Value {
    json!({ "token": OWNER_KEY, "tools": true, "owner": true, "session": SESSION,
            "expiresAt": "2099-01-01T00:00:00Z" })
}

fn refusal(status: u16, code: &str) -> Error {
    Error::from(CoreError {
        status,
        message: code.into(),
        code: Some(code.into()),
        interval: None,
        details: None,
    })
}

#[test]
fn only_an_answer_with_the_owner_grant_for_the_same_session_gives_the_owner_key() {
    assert_eq!(owner_key(SESSION, &granted()).as_deref(), Some(OWNER_KEY));
    let mut without = granted();
    without.as_object_mut().expect("object").remove("owner");
    for answer in [
        without,
        json!({ "token": OWNER_KEY, "tools": true, "owner": false, "session": SESSION }),
        json!({ "token": OWNER_KEY, "tools": true, "owner": true, "session": CHILD }),
        json!({ "token": OWNER_KEY, "tools": true, "owner": true }),
        json!({ "token": OWNER_KEY, "tools": false, "owner": true, "session": SESSION }),
        json!({ "tools": true, "owner": true, "session": SESSION }),
    ] {
        assert_eq!(owner_key(SESSION, &answer), None, "{answer}");
    }
}

#[test]
fn a_key_is_used_until_a_minute_before_it_expires_or_five_minutes_when_undated() {
    let at = chrono::DateTime::parse_from_rfc3339("2030-01-01T00:00:00Z")
        .expect("date")
        .timestamp_millis();
    let dated = json!({ "expiresAt": "2030-01-01T00:00:00Z" });
    assert_eq!(used_until(&dated, 0), at - 60_000);
    assert_eq!(used_until(&json!({}), 1_000), 1_000 + 5 * 60_000);
    assert_eq!(used_until(&json!({ "expiresAt": "soon" }), 1_000), 1_000 + 5 * 60_000);
}

#[test]
fn gateways_own_answer_keeps_the_machine_token_for_a_minute_and_a_failure_for_no_time() {
    assert_eq!(machine_until(&Ok(json!({})), 10), 10 + 60_000);
    assert_eq!(machine_until(&Err(refusal(404, "not_found")), 10), 10 + 60_000);
    assert_eq!(
        machine_until(&Err(refusal(403, "machine_token_scope")), 10),
        10 + 60_000
    );
    assert_eq!(machine_until(&Err(refusal(503, "unavailable")), 10), 10);
}

fn machine(url: &str) -> Client {
    Client::new(ClientOptions {
        api_key: Some("nx_machine".into()),
        ..ClientOptions::new(url)
    })
}

/// Asks `keys` for a client, then sends one call with it, so the stand-in sees which token it carries.
async fn call_with(keys: &OwnerKeys, url: &str, now: i64) {
    let client = keys.client(&machine(url), url, SESSION, None, now).await;
    let _ = client.get("/v1/me").await;
}

#[tokio::test]
async fn the_key_is_asked_for_once_while_it_holds_and_again_once_forgotten() {
    let (url, heads) = gateway_replies_heads(5, |route, _| match route {
        MINT => (200, granted()),
        _ => (200, json!({})),
    })
    .await;
    let keys = OwnerKeys::default();
    call_with(&keys, &url, 0).await;
    call_with(&keys, &url, 1).await;
    keys.forget().await;
    call_with(&keys, &url, 2).await;
    let heads = heads.await.expect("requests");
    let seen: Vec<(String, String)> = heads
        .iter()
        .map(|(head, _)| (route_of(head), authorization(head)))
        .collect();
    let owner = format!("Bearer {OWNER_KEY}");
    let me = "GET /v1/me".to_string();
    assert_eq!(
        seen,
        vec![
            (MINT.into(), "Bearer nx_machine".into()),
            (me.clone(), owner.clone()),
            (me.clone(), owner.clone()),
            (MINT.into(), "Bearer nx_machine".into()),
            (me, owner),
        ]
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&heads[0].1).expect("body"),
        json!({ "session": SESSION })
    );
}

#[tokio::test]
async fn a_gateway_that_gives_no_owner_key_keeps_the_machine_token_for_a_minute() {
    let (url, heads) = gateway_replies_heads(4, |route, _| match route {
        MINT => (404, json!({ "error": { "code": "not_found", "message": "No" } })),
        _ => (200, json!({})),
    })
    .await;
    let keys = OwnerKeys::default();
    call_with(&keys, &url, 0).await;
    call_with(&keys, &url, 59_999).await;
    // A minute later, Gateway is asked again.
    let _ = keys.client(&machine(&url), &url, SESSION, None, 60_000).await;
    let heads = heads.await.expect("requests");
    let routes: Vec<String> = heads.iter().map(|(head, _)| route_of(head)).collect();
    assert_eq!(routes, vec![MINT, "GET /v1/me", "GET /v1/me", MINT]);
    assert!(heads.iter().all(|(head, _)| authorization(head) == "Bearer nx_machine"));
}

/// A cloud machine's host, signed in to `url` as machine `cm_1`, holding its own session.
async fn cloud_host(url: &str, dir: &std::path::Path) -> Arc<HeadlessHost> {
    let credentials = crate::files::Credentials {
        gateway: url.into(),
        token: "nx_machine".into(),
        org: Some("acme".into()),
        label: "test".into(),
    };
    let host = Arc::new(HeadlessHost::new(
        Some(&credentials),
        dir.to_path_buf(),
        Hub::new(),
        Shell::sh(),
        true,
        LocalProvidersOptIn::Disabled,
    ));
    let runners = Arc::new(SessionRunners::new("nexus-host:cm_1".into()).on_cloud_machine("cm_1".into()));
    host.set_session_runners(runners.clone());
    let client = host.client().expect("signed in");
    let fence = runners.fence_for(&client, "t_lead").await.expect("fence");
    assert_eq!(fence.map(|fence| fence.session()).as_deref(), Some(SESSION));
    host
}

fn runner_taken() -> (u16, Value) {
    (
        200,
        json!({ "sessionId": SESSION, "runnerId": "nexus-host:cm_1", "fencingToken": 1,
                "leaseExpiresAt": "2099-01-01T00:00:00Z" }),
    )
}

fn child_start() -> CloudStart {
    CloudStart {
        repo: Some("acme/web".into()),
        agent: "claude".into(),
        model: None,
        prompt: "Fix it".into(),
        title: "Fix".into(),
        idempotency_key: "k1".into(),
        started_by: StartedBy::session(SESSION),
        permission_mode: PermissionMode::Auto,
    }
}

#[tokio::test]
async fn a_cloud_machines_subsession_starts_on_its_sessions_owner_key() {
    let (url, heads) = gateway_replies_heads(3, |route, _| match route {
        "POST /v1/cloud/machines/cm_1/runner" => runner_taken(),
        MINT => (200, granted()),
        START => (201, json!({ "id": CHILD, "state": "starting", "title": "Fix" })),
        _ => (404, json!({ "error": { "code": "not_found", "message": "No" } })),
    })
    .await;
    let dir = tempfile::tempdir().expect("dir");
    let host = cloud_host(&url, dir.path()).await;
    let sessions = host.cloud_sessions().expect("session routes");
    let started = sessions.start(child_start()).await.expect("started");
    assert_eq!(started.id, CHILD);
    let heads = heads.await.expect("requests");
    let seen: Vec<(String, String)> = heads
        .iter()
        .map(|(head, _)| (route_of(head), authorization(head)))
        .collect();
    assert_eq!(seen[1], (MINT.into(), "Bearer nx_machine".into()));
    assert_eq!(seen[2], (START.into(), format!("Bearer {OWNER_KEY}")));
    let body: Value = serde_json::from_slice(&heads[2].1).expect("start body");
    assert_eq!(body["startedBy"], json!({ "kind": "session", "id": SESSION }));
    assert_eq!(body["permissionMode"], "auto");
    assert!(host.history_secrets().expect("secrets").hides(OWNER_KEY));
}

#[tokio::test]
async fn without_the_grant_a_cloud_machines_subsession_keeps_the_machine_token_and_gateways_refusal() {
    let (url, heads) = gateway_replies_heads(3, |route, _| match route {
        "POST /v1/cloud/machines/cm_1/runner" => runner_taken(),
        MINT => (404, json!({ "error": { "code": "not_found", "message": "No" } })),
        START => (
            403,
            json!({ "error": { "code": "machine_token_scope",
                               "message": "a cloud machine's token acts only on its own machine" } }),
        ),
        _ => (404, json!({ "error": { "code": "not_found", "message": "No" } })),
    })
    .await;
    let dir = tempfile::tempdir().expect("dir");
    let host = cloud_host(&url, dir.path()).await;
    let sessions = host.cloud_sessions().expect("session routes");
    let refused = sessions.start(child_start()).await.expect_err("refused");
    assert_eq!(
        (refused.status, refused.code.as_deref()),
        (403, Some("machine_token_scope"))
    );
    let heads = heads.await.expect("requests");
    assert_eq!(route_of(&heads[2].0), START);
    assert_eq!(authorization(&heads[2].0), "Bearer nx_machine");
}
