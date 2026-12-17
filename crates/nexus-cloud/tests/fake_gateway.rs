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
async fn github_repositories_require_a_live_personal_connection() {
    use nexus_cloud::desktop::gateway::{GatewayCloud, no_github_connection, own_github, own_github_account_ids};

    let (_boat, gateway, client) = rig().await;
    let cloud = GatewayCloud::new(client).expect("signed in");
    gateway.set_own_repositories(vec![vec![
        json!({"fullName":"ada/web", "url":"https://github.com/ada/web"}),
    ]]);
    for rows in [
        vec![],
        vec![json!({"connector":"github", "scope":"org", "status":"active"})],
        vec![json!({"connector":"github", "scope":"user", "status":"needs_reconnect"})],
        vec![json!({"connector":"github", "scope":"user", "status":"active", "suspended":true})],
    ] {
        gateway.set_connections(rows);
        assert!(own_github(&cloud.connections().await.expect("connections")).is_none());
        let error = cloud.own_repos(None).await.expect_err("no personal connection");
        assert!(matches!(&error, nexus_cloud::Error::Api { status: 409, .. }));
        assert!(no_github_connection(&error));
    }
    gateway.set_connections(vec![
        json!({"connector":"github", "scope":"user", "status":"active", "account":"a"}),
    ]);
    let rows = cloud.connections().await.expect("personal connection");
    assert_eq!(own_github_account_ids(&rows), [String::from("a")].into());
    assert_eq!(cloud.own_repos(None).await.expect("list").repos.len(), 1);
    gateway.add_stranger(TOKEN);
    assert!(matches!(
        cloud.own_repos(None).await,
        Err(nexus_cloud::Error::Api { status: 409, .. })
    ));
}

#[test]
fn only_stable_personal_account_ids_identify_new_connections() {
    use nexus_client::connectors::read;
    use nexus_cloud::desktop::gateway::own_github_account_ids;

    let rows = read(&json!({"connections": [
        {"connector":"github", "scope":"user", "status":"active", "account":"a"},
        {"connector":"github", "scope":"user", "status":"active", "account":"a", "name":"renamed"},
        {"connector":"github", "scope":"user", "status":"active", "identity":"display"},
        {"connector":"github", "scope":"user", "status":"active", "account":" "},
        {"connector":"github", "scope":"user", "status":"active", "name":"no id"},
        {"connector":"github", "scope":"org", "status":"active", "account":"org"},
        {"connector":"github", "scope":"user", "status":"active", "account":"b", "suspended":true}
    ]}));
    assert_eq!(own_github_account_ids(&rows), [String::from("a")].into());
}

#[tokio::test]
async fn github_pages_match_the_displayed_repository_and_keep_the_cursor_opaque() {
    use nexus_cloud::desktop::gateway::GatewayCloud;

    let (_boat, gateway, client) = rig().await;
    let cloud = GatewayCloud::new(client).expect("signed in");
    gateway.set_connections(vec![
        json!({"connector":"github", "scope":"user", "status":"active", "account":"a"}),
    ]);
    gateway.set_own_repositories(vec![
        vec![
            json!({"fullName":"ada/web", "url":"https://github.com/ada/other"}),
            json!({"fullName":"ada/web", "url":"https://notgithub.com/ada/web"}),
            json!({"fullName":"ada/web", "url":"https://github.com/Ada/web", "private":true}),
        ],
        vec![json!({"fullName":"ada/api", "url":"https://github.com/ada/api"})],
    ]);
    let first = cloud.own_repos(None).await.expect("page one");
    assert_eq!(first.repos.len(), 1);
    assert!(first.repos[0].private);
    let second = cloud.own_repos(first.next.as_deref()).await.expect("page two");
    assert_eq!(second.repos[0].name, "ada/api");
    assert!(second.next.is_none());
    assert!(matches!(
        cloud.own_repos(Some("bad")).await,
        Err(nexus_cloud::Error::Api { status: 400, .. })
    ));
    assert!(gateway.calls().iter().all(|call| !call.github_token));
    gateway.set_own_repositories(vec![]);
    assert!(cloud.own_repos(None).await.expect("empty list").repos.is_empty());
}

#[tokio::test]
async fn github_route_errors_do_not_report_a_machine_outage() {
    use nexus_cloud::desktop::gateway::{GatewayCloud, no_github_connection};

    let (_boat, gateway, client) = rig().await;
    let cloud = GatewayCloud::new(client).expect("signed in");
    gateway.refuse_path("/connections", Some((404, "not_found")));
    assert!(no_github_connection(
        &cloud.connections().await.expect_err("old server")
    ));
    for status in [401, 403, 409, 502, 503] {
        gateway.refuse_path("/connections/github/repositories", Some((status, "github_unavailable")));
        let error = cloud.own_repos(None).await.expect_err("GitHub refused the request");
        assert_eq!(error.to_string(), "GitHub did not answer.");
        assert!(!no_github_connection(&error));
        assert!(
            cloud
                .list()
                .await
                .expect("machines still available")
                .machines
                .is_empty()
        );
    }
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
