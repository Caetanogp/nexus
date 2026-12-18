//! `nexus devices serve` answers a phone for the desktop app's computer while the app is away: only with the consent the
//! desktop app wrote in its link folder (`consent.json`), and as the desktop would. A session it starts there stays the
//! desktop's computer's: when the desktop app's host runs again, the session attaches to it.

use super::*;

use nexus_workbench::computer::{
    CallResult, ClientTransport, Device, Info, Invitation, InvitationRecord, JoinStatus, ListRemoval, Operation,
    Outbound, Outcome, Pairing, PairingAdmission, Reply, Request, RequestTarget, Transport,
};
use serde_json::{Value, json};

/// Gateway's computer routes, as the service needs them for a link request: each phone is one of the person's.
struct Gate;

fn none<T>() -> BoxFuture<'static, Result<T>> {
    Box::pin(async { Err("not in this test".to_string()) })
}

impl ClientTransport for Gate {
    fn computers(&self) -> BoxFuture<'_, Result<Value>> {
        none()
    }
    fn remove_from_list(&self, _: String) -> BoxFuture<'_, Result<ListRemoval>> {
        none()
    }
    fn seal_request(&self, _: String, _: String, _: Operation) -> BoxFuture<'_, Result<Outbound>> {
        none()
    }
    fn send_request(&self, _: Outbound) -> BoxFuture<'_, Result<CallResult>> {
        none()
    }
    fn get_request(&self, _: Outbound) -> BoxFuture<'_, Result<CallResult>> {
        none()
    }
    fn synced_page(&self, _: String, _: Option<i64>, _: Option<i64>, _: usize) -> BoxFuture<'_, Result<Value>> {
        none()
    }
    fn seal_command(&self, _: String, _: String, _: Action) -> BoxFuture<'_, Result<Outbound>> {
        none()
    }
    fn send_command(&self, _: Outbound) -> BoxFuture<'_, Result<Value>> {
        none()
    }
    fn get_command(&self, _: String, _: String) -> BoxFuture<'_, Result<Value>> {
        none()
    }
}

impl Transport for Gate {
    fn seal_join(&self, _: Invitation, _: String) -> BoxFuture<'_, Result<Outbound>> {
        none()
    }
    fn poll_join(&self, _: Outbound) -> BoxFuture<'_, Result<(JoinStatus, String)>> {
        none()
    }
    fn admission_sender(&self, _: String) -> BoxFuture<'_, Result<bool>> {
        Box::pin(async { Ok(true) })
    }
    fn device(&self) -> BoxFuture<'_, Result<Device>> {
        none()
    }
    fn presence(&self, _: Info, _: bool) -> BoxFuture<'_, Result<()>> {
        none()
    }
    fn requests<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Vec<Request>>> {
        none()
    }
    fn claim(&self, _: RequestTarget) -> BoxFuture<'_, Result<bool>> {
        none()
    }
    fn seal_reply(&self, _: RequestTarget, _: Outcome) -> BoxFuture<'_, Result<Reply>> {
        none()
    }
    fn deliver(&self, _: Reply) -> BoxFuture<'_, Result<()>> {
        none()
    }
    fn invitation(&self, _: Info, _: bool) -> BoxFuture<'_, Result<Invitation>> {
        none()
    }
    fn pairings(&self, _: InvitationRecord) -> BoxFuture<'_, Result<Vec<Pairing>>> {
        none()
    }
    fn approve_pairing(&self, _: Pairing, _: PairingAdmission) -> BoxFuture<'_, Result<()>> {
        none()
    }
    fn publish_pairing_decision(&self, _: InvitationRecord) -> BoxFuture<'_, Result<()>> {
        none()
    }
}

/// The service's account: the CLI device `dev_cli`, with Gateway's computer routes.
struct Service(Phone, Gate);

impl Backend for Service {
    fn identity(&self) -> &Identity {
        self.0.identity()
    }
    fn allow_local_cache(&self) -> bool {
        true
    }
    fn policy(&self) -> BoxFuture<'_, Result<Policy>> {
        self.0.policy()
    }
    fn head(&self, thread: &str) -> BoxFuture<'_, Result<Option<u64>>> {
        self.0.head(thread)
    }
    fn key(
        &self,
        thread: &str,
        head: Option<u64>,
        policy: ContentPolicy,
    ) -> BoxFuture<'_, Result<Arc<dyn ContentKey>>> {
        self.0.key(thread, head, policy)
    }
    fn append(&self, batch: Batch) -> BoxFuture<'_, Result<u64>> {
        self.0.append(batch)
    }
    fn delete(&self, thread: &str) -> BoxFuture<'_, Result<()>> {
        self.0.delete(thread)
    }
    fn supports_control(&self) -> bool {
        true
    }
    fn computer(&self) -> Option<&dyn Transport> {
        Some(&self.1)
    }
    fn link_access(&self) -> Option<LinkAccess> {
        self.0.link_access()
    }
    fn link_device(&self) -> BoxFuture<'_, Result<String>> {
        self.0.link_device()
    }
    fn link_sign(&self, message: &[u8]) -> Option<[u8; 64]> {
        self.0.link_sign(message)
    }
}

const GATEWAY: &str = "https://gw.example";
const PHONE: &str = "dev_phone";

/// `nexus devices serve` on a machine whose desktop app keeps its link folder `desktop`, and the desktop's project
/// folder `desk`, with Claude settings of its own. The service's store is `data/workbench.sqlite3`.
struct Away {
    s: Setup,
    backend: Arc<Service>,
    api: nexus_workbench::api::Api,
    data: std::path::PathBuf,
    desktop: std::path::PathBuf,
    desk: std::path::PathBuf,
}

async fn away(name: &str, gateway: &str) -> Away {
    // Short: a Unix socket's path is limited to about 100 bytes.
    let tag = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    let (data, desktop) = (
        std::path::PathBuf::from("/tmp").join(format!("nxl-s-{tag}")),
        std::path::PathBuf::from("/tmp").join(format!("nxl-d-{tag}")),
    );
    std::fs::create_dir_all(&data).expect("folder");
    std::fs::create_dir_all(&desktop).expect("folder");
    let s = setup_with_workbench(
        name,
        bounded(),
        true,
        |config| nexus_workbench::Config {
            desktop_link: Some(desktop.clone()),
            ..config
        },
        |_, host, config| {
            let store = nexus_workbench::store::Store::open(&data.join("workbench.sqlite3")).expect("store");
            nexus_workbench::Workbench::new(store, host, config).expect("workbench")
        },
    );
    s.host.computer_choices.store(true, Ordering::SeqCst);
    let desk = s.root.join("desk");
    std::fs::create_dir_all(desk.join(".claude")).expect("folder");
    std::fs::write(
        desk.join(".claude/settings.json"),
        r#"{"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "./run.sh"}]}]}}"#,
    )
    .expect("written");
    let backend = Arc::new(Service(
        Phone {
            identity: Identity {
                scope: "gw|org".into(),
                user: "person-a".into(),
            },
            heads: Mutex::default(),
            link: Some(Linked {
                access: LinkAccess {
                    gateway: gateway.into(),
                    tenant_id: "org".into(),
                    person_id: "person-a".into(),
                    token: "token".into(),
                    client: "test".into(),
                },
                device: "dev_cli".into(),
                key: DeviceKey::generate(),
            }),
        },
        Gate,
    ));
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let api = crate::api::api_for(s.workbench.clone(), s.root.clone());
    Away {
        s,
        backend,
        api,
        data,
        desktop,
        desk,
    }
}

impl Away {
    /// The desktop app's consent, as its link host writes it: Remote control `enabled`, scoped to the phones in
    /// `granted` when there are any, and the project in `desk`, whose Claude settings the person trusts.
    fn consent(&self, enabled: bool, granted: &[&str]) {
        let consent = json!({
            "version": 1, "scope": "gw|org", "owner": "person-a", "computerId": "c_desk", "generation": 1,
            "enabled": enabled, "scoped": !granted.is_empty(), "granted": granted, "revoked": [],
            "projects": [{"id": "p_desk", "name": "desk", "path": self.desk.to_string_lossy(), "defaults": null,
                "claudeTrust": true}],
        });
        std::fs::write(
            self.desktop.join("consent.json"),
            serde_json::to_vec(&consent).expect("json"),
        )
        .expect("written");
    }

    /// The phone's request to the desktop's computer, as the service answers it on the link.
    async fn request(&self, operation: Value) -> Value {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_millis() as i64;
        let body = json!({
            "version": 1, "kind": "computerRequest",
            "scope": {"gateway": self.backend.0.link.as_ref().expect("linked").access.gateway,
                "tenantId": "org", "personId": "person-a"},
            "computerId": "c_desk", "id": uuid::Uuid::new_v4().to_string(), "senderDeviceId": PHONE,
            "runnerDeviceId": "dev_cli", "generation": 1, "issuedAt": now, "expiresAt": now + 10_000,
            "operation": operation,
        });
        self.api
            .desktop_link_request(&self.desktop, "c_desk", PHONE, body)
            .await["result"]
            .clone()
    }

    /// The desk project's revision, as the phone reads it before a start.
    async fn revision(&self) -> String {
        let result = self.request(json!({"kind": "describeProjects"})).await;
        assert_eq!(result["kind"], "projects", "{result}");
        let project = &result["projects"][0];
        assert_eq!(project["id"], "p_desk", "the desktop's project: {result}");
        project["revision"].as_str().expect("revision").to_string()
    }

    async fn start(&self, revision: &str) -> Value {
        self.request(json!({"kind": "startSession", "projectId": "p_desk", "revision": revision, "text": "Hello"}))
            .await
    }

    fn launches(&self) -> usize {
        self.s.host.launches.lock().expect("launches").len()
    }

    async fn end(self) {
        self.s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(&self.data);
        let _ = std::fs::remove_dir_all(&self.desktop);
        let _ = std::fs::remove_dir_all(&self.s.root);
    }
}

fn refused(result: &Value, code: &str) {
    assert_eq!(
        (result["kind"].as_str(), result["code"].as_str()),
        (Some("refused"), Some(code)),
        "{result}"
    );
}

/// The desktop app turned Remote control off: the service starts nothing on its computer.
#[tokio::test]
async fn the_desktops_switch_off_refuses_a_start() {
    let a = away("dl-away-off", GATEWAY).await;
    a.consent(true, &[]);
    let revision = a.revision().await;
    a.consent(false, &[]);
    refused(&a.start(&revision).await, "unavailable");
    assert_eq!(a.launches(), 0, "no session started");
    a.end().await;
}

/// No consent to read, or one for another generation of the computer: the service answers nothing.
#[tokio::test]
async fn no_consent_refuses_every_request() {
    let a = away("dl-away-none", GATEWAY).await;
    let result = a.request(json!({"kind": "describeProjects"})).await;
    refused(&result, "unavailable");
    assert!(
        result["message"].as_str().is_some_and(|m| m.contains("desktop app")),
        "{result}"
    );
    a.consent(true, &[]);
    let revision = a.revision().await;
    std::fs::remove_file(a.desktop.join("consent.json")).expect("removed");
    refused(&a.start(&revision).await, "unavailable");
    let stale = json!({
        "version": 1, "scope": "gw|org", "owner": "person-a", "computerId": "c_desk", "generation": 2,
        "enabled": true, "scoped": false, "granted": [], "revoked": [], "projects": [],
    });
    std::fs::write(a.desktop.join("consent.json"), stale.to_string()).expect("written");
    refused(&a.request(json!({"kind": "describeProjects"})).await, "unavailable");
    assert_eq!(a.launches(), 0, "no session started");
    a.end().await;
}

/// The desktop scoped control to other phones: this phone may not start a session there.
#[tokio::test]
async fn a_phone_the_desktop_did_not_grant_is_refused() {
    let a = away("dl-away-grant", GATEWAY).await;
    a.consent(true, &[]);
    let revision = a.revision().await;
    a.consent(true, &["dev_other"]);
    refused(&a.start(&revision).await, "device_not_connected");
    assert_eq!(a.launches(), 0, "no session started");
    a.end().await;
}

/// A phone the desktop granted starts a session in the desktop's project folder, with the desktop's Claude trust
/// answer for it. The service keeps no trust of its own for that folder.
#[tokio::test]
async fn a_granted_phone_starts_a_session_in_the_desktops_project() {
    let a = away("dl-away-start", GATEWAY).await;
    a.consent(true, &[PHONE]);
    let revision = a.revision().await;
    let result = a.start(&revision).await;
    assert_eq!(result["kind"], "created", "{result}");
    let launch = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(launch) = a.s.host.launches.lock().expect("launches").last().cloned() {
                return launch;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("a launch in time");
    assert_eq!(
        std::fs::canonicalize(&launch.cwd).expect("cwd"),
        std::fs::canonicalize(&a.desk).expect("desk"),
        "in the desktop's project folder"
    );
    assert!(
        !launch
            .args
            .windows(2)
            .any(|pair| pair[0] == "--setting-sources" && pair[1] == "user"),
        "the desktop trusts the project's Claude settings: {:?}",
        launch.args
    );
    let project =
        a.s.workbench
            .projects()
            .expect("projects")
            .into_iter()
            .find(|project| project.path == a.desk.to_string_lossy())
            .expect("the desktop's folder is a project here");
    let trust = a.s.workbench.claude_trust(&project.id).expect("trust");
    assert_eq!(trust.trusted, None, "the service keeps no answer of its own");
    a.end().await;
}

/// A session the service started on the desktop's computer while the desktop app was away stays there: when the
/// desktop app's host runs again and carries the account, the session attaches to it.
#[tokio::test]
async fn a_session_started_while_the_desktop_was_away_stays_the_desktops() {
    let gateway = FakeGateway::start().await;
    let a = away("dl-away-back", &gateway.url).await;
    a.consent(true, &[PHONE]);
    // The link itself goes up only while the service's own Remote control is on.
    a.s.workbench.set_code_control(true).expect("enable");
    let json = serde_json::to_string(&desktop_computer()).expect("json");
    rusqlite::Connection::open(a.data.join("workbench.sqlite3"))
        .expect("store")
        .execute(
            "insert into link_settings(key,value) values('desktop_computer',?1)",
            [format!("gw|org\nperson-a\n{json}")],
        )
        .expect("kept");
    let serving = tokio::spawn({
        let api = crate::api::api_for(a.s.workbench.clone(), a.s.root.clone());
        async move { api.run_device_link_until_shutdown().await }
    });
    until("the service hosts the desktop's computer", || {
        nexus_link::local::held(&a.desktop) && gateway.dials_of("c_desk") > 0
    })
    .await;

    let revision = a.revision().await;
    let result = a.start(&revision).await;
    assert_eq!(result["kind"], "created", "{result}");
    assert_eq!(
        result["origin"]["computerId"], "c_desk",
        "the phone reads the session as the desktop computer's: {result}"
    );
    let sync = result["threadId"].as_str().expect("thread").to_string();
    assert!(a.s.workbench.sync_sessions_once().await.failures.is_empty());

    // The desktop app starts and carries the account: the session attaches to its host.
    let app = Desktop::take(&a.desktop).await;
    let _carried = app.carry("gw|org\nperson-a");
    until_within(
        "the session attaches to the desktop's host",
        Duration::from_secs(30),
        || app.hub.owns(&sync),
    )
    .await;

    app.quit().await;
    a.s.workbench.shutdown().await;
    let _ = serving.await;
    gateway.task.abort();
    a.end().await;
}
