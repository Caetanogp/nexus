//! The agent's tools key ([`super::agent_tools_key_for`]): the cloud session it names, an older Gateway's answer, and
//! a cloud machine that never keeps the machine's key.

use std::sync::{Arc, Mutex};

use nexus_client::Client;
use serde_json::{Value, json};

use super::tests::fake_gateway;
use super::{SessionKeyPolicy, agent_tools_key_for};
use crate::event::SessionAgent;

const SESSION: &str = "cs_0123456789abcdef0123456789abcdef01234567";

/// A Gateway that answers the tools route with `answer`, and keeps each request body it read.
async fn gateway(answer: Option<(u16, Value)>) -> (Client, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    nexus_client::install_tls();
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    let (url, server) = fake_gateway(move |path, body| {
        assert_eq!(path, "/v1/agents/tools-token");
        seen.lock()
            .expect("request bodies")
            .push(serde_json::from_str(body).unwrap_or(Value::Null));
        answer.clone()
    })
    .await;
    let mut options = nexus_client::ClientOptions::new(&url);
    options.retry = false;
    (Client::new(options), bodies, server)
}

#[tokio::test]
async fn the_tools_key_request_names_the_cloud_session_when_the_host_knows_it() {
    let answer = json!({ "token": "nxa_tools", "tools": true, "session": SESSION });
    let (client, bodies, server) = gateway(Some((200, answer))).await;
    let key = agent_tools_key_for(
        &client,
        SessionAgent::Nexus,
        Some(SESSION),
        SessionKeyPolicy::CloudMachine,
    )
    .await;
    assert_eq!(key, Ok(Some("nxa_tools".into())));
    // A request that names no session keeps the key, as before.
    let key = agent_tools_key_for(&client, SessionAgent::Nexus, None, SessionKeyPolicy::Local).await;
    assert_eq!(key, Ok(Some("nxa_tools".into())));
    // An id that is not a cloud session's is not sent.
    let key = agent_tools_key_for(&client, SessionAgent::Nexus, Some("t_thread"), SessionKeyPolicy::Local).await;
    assert_eq!(key, Ok(Some("nxa_tools".into())));
    assert_eq!(
        *bodies.lock().expect("request bodies"),
        [json!({ "session": SESSION }), json!({}), json!({})]
    );
    server.abort();
}

#[tokio::test]
async fn an_answer_without_the_session_still_gives_a_key_that_names_no_session() {
    let older = json!({ "token": "nxa_tools", "tools": true });
    let (client, bodies, server) = gateway(Some((200, older))).await;
    for policy in [SessionKeyPolicy::CloudMachine, SessionKeyPolicy::Local] {
        let key = agent_tools_key_for(&client, SessionAgent::Nexus, Some(SESSION), policy).await;
        assert_eq!(key, Ok(Some("nxa_tools".into())), "{policy:?}");
    }
    assert_eq!(bodies.lock().expect("request bodies").len(), 2);
    server.abort();
}

#[tokio::test]
async fn a_cloud_machine_refuses_the_launch_when_gateway_refuses_the_tools_key() {
    let foreign = json!({ "error": { "message": "not yours", "code": "agent_session_token" } });
    let (client, _, server) = gateway(Some((403, foreign))).await;
    let cloud = agent_tools_key_for(
        &client,
        SessionAgent::Nexus,
        Some(SESSION),
        SessionKeyPolicy::CloudMachine,
    )
    .await;
    assert!(
        matches!(&cloud, Err(message) if message.contains("Start a local session")),
        "{cloud:?}"
    );
    // Off a cloud machine, the launch keeps its own key, as before.
    let local = agent_tools_key_for(&client, SessionAgent::Nexus, Some(SESSION), SessionKeyPolicy::Local).await;
    assert_eq!(local, Ok(None));
    server.abort();
}

#[tokio::test]
async fn a_cloud_machine_keeps_its_key_where_the_tools_route_is_off() {
    let off = json!({ "error": { "message": "no such endpoint", "code": "not_found" } });
    let (client, _, server) = gateway(Some((404, off))).await;
    for policy in [SessionKeyPolicy::CloudMachine, SessionKeyPolicy::Local] {
        let key = agent_tools_key_for(&client, SessionAgent::Nexus, Some(SESSION), policy).await;
        assert_eq!(key, Ok(None), "{policy:?}");
    }
    server.abort();
}

#[tokio::test]
async fn an_answer_for_another_session_stops_the_launch() {
    let other = json!({ "token": "nxa_tools", "tools": true, "session": "cs_other" });
    let (client, _, server) = gateway(Some((200, other))).await;
    for policy in [SessionKeyPolicy::CloudMachine, SessionKeyPolicy::Local] {
        let key = agent_tools_key_for(&client, SessionAgent::Nexus, Some(SESSION), policy).await;
        assert!(
            matches!(&key, Err(message) if message.contains("another session")),
            "{policy:?}: {key:?}"
        );
    }
    server.abort();
}
