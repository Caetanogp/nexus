//! Gateway's machine routes after sessions: a session's start makes its machine, so `/v1/cloud/machines` takes no
//! create, and a create that an older client still sends gets 404 and makes nothing.
#![cfg(feature = "fake")]

use bytes::Bytes;
use nexus_client::{Client, ClientOptions, Exchange, Method};
use nexus_cloud::fake::{Config, FakeBoat};
use nexus_cloud::fake_gateway::{FakeGateway, GatewayConfig};
use serde_json::{Value, json};

const TOKEN: &str = "nxd_laptop";

async fn rig() -> (FakeBoat, FakeGateway, Client) {
    let boat = FakeBoat::start(Config::default())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let gateway = FakeGateway::start(GatewayConfig {
        tokens: vec![TOKEN.into()],
        boat_url: boat.url(),
        boat_key: "boat_fake".into(),
        capacity: None,
    })
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    let options = ClientOptions {
        api_key: Some(TOKEN.into()),
        retry: false,
        ..ClientOptions::new(&gateway.url())
    };
    (boat, gateway, Client::new(options))
}

async fn send(client: &Client, method: Method, path: &str, body: Option<Value>) -> Exchange {
    let body = body.map(|body| Bytes::from(serde_json::to_vec(&body).unwrap_or_default()));
    client
        .exchange(method.clone(), path, &[], body)
        .await
        .unwrap_or_else(|e| panic!("{method} {path}: {e}"))
}

fn json_of(exchange: &Exchange) -> Value {
    serde_json::from_slice(&exchange.body).unwrap_or(Value::Null)
}

/// The machines Gateway lists, by id, in order.
async fn listed(client: &Client) -> Vec<String> {
    let answer = send(client, Method::GET, "/v1/cloud/machines", None).await;
    assert_eq!(answer.status, 200, "{}", String::from_utf8_lossy(&answer.body));
    json_of(&answer)["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|machine| machine["id"].as_str().map(String::from))
        .collect()
}

#[tokio::test]
async fn a_machine_create_through_cloud_machines_is_gone() {
    let (_boat, _gateway, client) = rig().await;
    assert_eq!(listed(&client).await, Vec::<String>::new(), "no machine before a start");

    // A session's start is what makes a machine.
    let started = send(
        &client,
        Method::POST,
        "/v1/sessions",
        Some(json!({ "prompt": "Fix the login", "agent": "claude" })),
    )
    .await;
    assert!(
        (200..300).contains(&started.status),
        "{}",
        String::from_utf8_lossy(&started.body)
    );
    let session = json_of(&started);
    let session_id = session["id"].as_str().unwrap_or_default().to_string();
    let machine = session["machine"]["id"].as_str().unwrap_or_default().to_string();
    assert!(session_id.starts_with("cs_"), "{session}");
    assert!(machine.starts_with("cm_"), "{session}");
    assert_eq!(listed(&client).await, vec![machine.clone()], "the session's machine");

    // The create that made a machine before machines belonged to sessions: it is not a route, and it makes nothing.
    let created = send(
        &client,
        Method::POST,
        "/v1/cloud/machines",
        Some(json!({ "sessionId": session_id, "title": "Fix the login" })),
    )
    .await;
    assert_eq!(created.status, 404, "{}", String::from_utf8_lossy(&created.body));
    assert_eq!(
        json_of(&created)["error"]["code"],
        "not_found",
        "{:?}",
        json_of(&created)
    );
    assert_eq!(
        listed(&client).await,
        vec![machine],
        "the same one machine: the create made none"
    );
}
