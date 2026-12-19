use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use nexus_client::{Client, ClientOptions};
use nexus_desktop_core::settings::Settings;
use nexus_remote::client::Pushed;
use nexus_remote::install::{Fetch, Installer, Source};
use nexus_remote::machine::{Opened, Sink};
use nexus_remote::ssh::Target;
use serde_json::{Value, json};

use crate::fake_gateway::{FakeGateway, GatewayCall, GatewayConfig};
use crate::link::Provision;

use super::*;

mod deleted;
mod repos;

const TOKEN: &str = "nxd_test";
const TOKEN_OTHER: &str = "nxd_other";

struct TestEnv {
    settings: Mutex<Settings>,
    vault: Vault,
    gateway: Mutex<Option<Client>>,
    events: Mutex<Vec<String>>,
    data: PathBuf,
}

impl CloudEnv for TestEnv {
    fn settings(&self) -> Settings {
        self.settings.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn update_settings(&self, change: &mut dyn FnMut(&mut Settings)) -> Result<(), String> {
        let mut settings = self.settings.lock().map_err(|e| e.to_string())?;
        change(&mut settings);
        Ok(())
    }

    fn vault(&self) -> Vault {
        self.vault.clone()
    }

    fn gateway(&self) -> Option<Client> {
        self.gateway.lock().ok().and_then(|g| g.clone())
    }

    fn emit(&self, event: &str, _payload: Value) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event.to_string());
        }
    }

    fn sink(&self, _machine: &str) -> Arc<dyn Sink> {
        Arc::new(NoSink)
    }

    fn source(&self) -> Source {
        Source::Local {
            path: self.data.join("unused"),
        }
    }

    fn fetch(&self) -> Option<Fetch> {
        None
    }

    fn data_dir(&self) -> PathBuf {
        self.data.clone()
    }

    /// No machine is ever reached: these tests read Gateway only.
    fn provision<'a>(
        &'a self,
        _target: &'a Target,
        _setup: &'a Provision,
    ) -> BoxFuture<'a, Result<HashMap<String, String>, crate::Error>> {
        Box::pin(async { Ok(HashMap::new()) })
    }

    fn open_host(&self, _installer: Installer) -> BoxFuture<'static, Result<Opened, String>> {
        Box::pin(async { Err("no machine in these tests".into()) })
    }
}

struct NoSink;

impl Sink for NoSink {
    fn retire_draft(&self, _thread: &str, _target: nexus_workbench::draft_boundary::DraftTarget<'_>) {}

    fn push(&self, _push: &Pushed) {}
    fn status(&self, _status: &Status) {}
}

/// The fake Gateway on its own: its boat is never called, since these tests start no machine.
async fn fake() -> FakeGateway {
    FakeGateway::start(GatewayConfig {
        tokens: vec![TOKEN.into(), TOKEN_OTHER.into()],
        boat_url: "http://127.0.0.1:1".into(),
        boat_key: "boat_fake".into(),
        capacity: None,
    })
    .await
    .expect("the fake Gateway")
}

async fn cloud_with(gateway: &FakeGateway, options: Options) -> (Arc<TestEnv>, Cloud) {
    let mut client_options = ClientOptions::new(&gateway.url());
    client_options.api_key = Some(TOKEN.into());
    let env = Arc::new(TestEnv {
        settings: Mutex::new(Settings::default()),
        vault: Vault::Memory(Default::default()),
        gateway: Mutex::new(Some(Client::new(client_options))),
        events: Mutex::new(Vec::new()),
        data: std::env::temp_dir(),
    });
    let cloud = Cloud::new(env.clone(), options);
    (env, cloud)
}

/// The app around the fake Gateway, signed in as the person.
async fn cloud(gateway: &FakeGateway) -> (Arc<TestEnv>, Cloud) {
    cloud_with(gateway, Options::default()).await
}

fn sign_in(env: &TestEnv, gateway: &FakeGateway, token: &str) {
    let mut options = ClientOptions::new(&gateway.url());
    options.api_key = Some(token.into());
    *env.gateway.lock().expect("the test Gateway") = Some(Client::new(options));
}

/// A GitHub token kept on this computer, for the sign-in now: the keychain entry and settings' tag of it.
fn keep_token(env: &TestEnv) {
    let client = env.gateway().expect("signed in");
    env.vault.set(GITHUB_ACCOUNT, "gho_local").expect("the memory vault");
    env.update_settings(&mut |settings| {
        settings.cloud = Some(CloudAccountSetting {
            owner: Some(owner_tag(&client)),
            github_user: Some("me".into()),
            github_saved_at: Some(1),
            ..CloudAccountSetting::default()
        });
    })
    .expect("settings");
}

fn calls_to(gateway: &FakeGateway, path: &str) -> Vec<GatewayCall> {
    gateway.calls().into_iter().filter(|call| call.path == path).collect()
}

#[tokio::test]
async fn a_persons_own_github_connection_counts_as_connected() {
    let gateway = fake().await;
    gateway.set_connections(vec![
        json!({ "connector": "github", "scope": "org", "account": "org-1", "name": "acme",
            "status": "active" }),
        json!({ "connector": "github", "scope": "user", "account": "a1", "name": "ada", "status": "active" }),
    ]);
    let (env, cloud) = cloud(&gateway).await;
    let account = cloud.account().await;
    assert!(account.github.connected, "the connection alone connects it");
    assert_eq!(account.github.via.as_deref(), Some("connector"));
    assert!(env.vault.get(GITHUB_ACCOUNT).is_none());
    let saved = env.settings().cloud.unwrap_or_default();
    assert!(saved.github_saved_at.is_none());
    assert!(saved.github_user.is_none());
    assert_eq!(
        account.github.user.as_deref(),
        Some("ada"),
        "not the organization's account"
    );
    assert_eq!(account.github.saved_at, None);
    assert_eq!(calls_to(&gateway, "/connections").len(), 1);
}

#[tokio::test]
async fn the_organizations_github_account_is_not_a_connection() {
    let gateway = fake().await;
    gateway.set_connections(vec![
        json!({ "connector": "github", "scope": "org", "account": "org-1", "name": "acme",
            "status": "active" }),
        json!({ "connector": "github", "scope": "user", "account": "a1", "name": "ada",
            "status": "needs_reconnect" }),
    ]);
    let (_env, cloud) = cloud(&gateway).await;
    let account = cloud.account().await;
    assert!(!account.github.connected);
    assert_eq!(account.github.via, None);
    assert_eq!(account.github.user, None);
}

#[tokio::test]
async fn a_suspended_connection_is_not_live_and_a_new_sign_in_gets_none() {
    let gateway = fake().await;
    let (env, cloud) = cloud(&gateway).await;
    gateway.set_connections(vec![
        json!({ "connector": "github", "scope": "org", "account": "org-1", "status": "active" }),
        json!({ "connector": "github", "scope": "user", "account": "a1", "name": "ada",
            "status": "active", "suspended": true }),
    ]);
    assert!(!cloud.account().await.github.connected, "a suspended row is not live");
    gateway.set_connections(vec![
        json!({ "connector": "github", "scope": "user", "account": "a1", "name": "ada", "status": "active" }),
    ]);
    assert!(cloud.account().await.github.connected);
    gateway.refuse_path("/connections", Some((503, "provider_down")));
    assert!(
        cloud.account().await.github.connected,
        "a temporary error keeps the last answer"
    );
    sign_in(&env, &gateway, TOKEN_OTHER);
    assert!(
        !cloud.account().await.github.connected,
        "another sign-in gets none of the old answer"
    );
    gateway.refuse_path("/connections", None);
    assert!(cloud.account().await.github.connected);
    let owner = cloud.inner.owner().expect("signed in");
    gateway.refuse_path("/connections", Some((401, "unauthorized")));
    assert!(
        !cloud.account().await.github.connected,
        "401 revokes the cached connection"
    );
    assert!(
        cloud.inner.still(owner).is_err(),
        "401 invalidates the sign-in generation"
    );
}

#[tokio::test]
async fn a_token_kept_here_is_the_local_github_and_wins_over_the_connection() {
    let gateway = fake().await;
    gateway.set_connections(vec![
        json!({ "connector": "github", "scope": "user", "account": "a1", "name": "ada", "status": "active" }),
    ]);
    let (env, cloud) = cloud(&gateway).await;
    keep_token(&env);
    let account = cloud.account().await;
    assert!(account.github.connected);
    assert_eq!(account.github.via.as_deref(), Some("local"));
    assert_eq!(account.github.user.as_deref(), Some("me"));
    assert_eq!(account.github.saved_at, Some(1));
}

#[tokio::test]
async fn a_late_empty_answer_cannot_replace_a_new_connection() {
    let gateway = fake().await;
    let (env, cloud) = cloud(&gateway).await;
    cloud.sync().await.expect("machines");
    let (arrived, waiting) = tokio::sync::oneshot::channel();
    let (release, resume) = std::sync::mpsc::channel();
    let first = Mutex::new(Some((arrived, resume)));
    let observer = nexus_client::Observer::new(move |answer| {
        if answer.path != nexus_client::connectors::CONNECTIONS {
            return;
        }
        let response = first.lock().expect("first response").take();
        if let Some((arrived, resume)) = response {
            arrived.send(()).expect("first read");
            resume.recv_timeout(Duration::from_secs(10)).expect("release");
        }
    });
    let client = env.gateway().expect("signed in").observed(observer);
    *env.gateway.lock().expect("Gateway") = Some(client);
    let previous = cloud.clone();
    // The observer waits synchronously. Keep the runtime free to serve the next Gateway request.
    let runtime = tokio::runtime::Handle::current();
    let pending = tokio::task::spawn_blocking(move || runtime.block_on(previous.account()));
    tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .expect("response")
        .expect("first read");
    gateway.set_connections(vec![
        json!({"connector":"github", "scope":"user", "account":"a1", "status":"active"}),
    ]);
    assert!(cloud.account().await.github.connected);
    release.send(()).expect("release");
    pending.await.expect("old read");
    gateway.refuse_path("/connections", Some((503, "provider_down")));
    assert!(
        cloud.account().await.github.connected,
        "the newer answer must stay cached"
    );
}

#[tokio::test]
async fn a_failed_connections_read_keeps_the_last_answer() {
    let gateway = fake().await;
    gateway.set_connections(vec![
        json!({ "connector": "github", "scope": "user", "account": "a1", "name": "ada", "status": "active" }),
    ]);
    let (_env, cloud) = cloud(&gateway).await;
    assert!(cloud.account().await.github.connected);
    gateway.refuse_path("/connections", Some((503, "provider_down")));
    cloud.sync().await.expect("the machine list still answers");
    let account = cloud.account().await;
    assert!(account.github.connected, "the last answer stays");
    assert_eq!(account.github.user.as_deref(), Some("ada"));
    assert!(
        account.availability.available,
        "the connector outage is not a machine outage"
    );
}

/// The connector's own rows: a `github` row that is the person's, and one that is another connector's.
#[test]
fn reads_the_persons_own_live_github_connection() {
    use nexus_client::connectors::{Connection, Connections};
    let row = |connector: &str, scope: &str, status: &str| Connection {
        connector: Some(connector.into()),
        scope: Some(scope.into()),
        status: Some(status.into()),
        name: Some("ada".into()),
        ..Connection::default()
    };
    let connections = |rows: Vec<Connection>| Connections { connections: rows };
    assert_eq!(
        own_github(&connections(vec![row("github", "user", "active")]))
            .and_then(|c| c.name)
            .as_deref(),
        Some("ada")
    );
    for rows in [
        vec![row("github", "org", "active")],
        vec![row("github", "user", "needs_reconnect")],
        vec![row("linear", "user", "active")],
        vec![Connection {
            suspended: Some(true),
            ..row("github", "user", "active")
        }],
        vec![],
    ] {
        assert_eq!(own_github(&connections(rows)), None);
    }
}

#[test]
fn the_accounts_github_step_names_where_it_connects() {
    use nexus_client::connectors::Connection;
    let connection = Connection {
        name: Some("ada".into()),
        ..Connection::default()
    };
    assert_eq!(
        github_account(false, None, None, None),
        GithubAccount {
            connected: false,
            user: None,
            saved_at: None,
            via: None,
        }
    );
    let connector = github_account(false, None, None, Some(&connection));
    assert_eq!(
        (connector.connected, connector.user.as_deref(), connector.via.as_deref()),
        (true, Some("ada"), Some("connector"))
    );
    let local = github_account(true, Some("me".into()), Some(7), Some(&connection));
    assert_eq!(
        (
            local.connected,
            local.user.as_deref(),
            local.saved_at,
            local.via.as_deref()
        ),
        (true, Some("me"), Some(7), Some("local"))
    );
    assert_eq!(
        serde_json::to_value(&local).unwrap_or_default()["via"],
        json!("local"),
        "the screens read the same field"
    );
}
