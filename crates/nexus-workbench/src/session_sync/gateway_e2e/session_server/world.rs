//! What every scenario of the session server test shares: Gateway's two copies, the person, the desktop app and the
//! phone, set up once in order.

use std::path::{Path, PathBuf};

use tokio::task::JoinHandle;

use super::super::computer::AgentMachine;
use super::super::control::{ControlHost, control_wait};
use super::super::*;
use super::harness::{Findings, Phone, Router, Setup, copies, free_port, outcome, proof, signed, within};
use crate::api::Api;
use crate::event::{PermissionMode, SessionAgent, StoredEvent, Via};

pub(super) fn turns(events: &[StoredEvent]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event.event, WbEvent::TurnEnd { .. }))
        .count()
}

pub(super) fn prompts(events: &[StoredEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.event {
            WbEvent::User { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

pub(super) fn last_seq(sessions: &[Value], id: &str) -> Option<i64> {
    sessions
        .iter()
        .find(|session| session["sessionId"] == id)
        .and_then(|session| session["lastSeq"].as_i64())
}

/// The desktop app over one store: its workbench, and the loops the app runs while it is open.
pub(super) struct Desktop {
    pub(super) wb: Workbench,
    pub(super) api: Api,
    loops: Vec<JoinHandle<()>>,
}

impl Desktop {
    fn open(path: &Path, host: Arc<ControlHost>, scope: &str, machine: Arc<AgentMachine>) -> Desktop {
        let wb = Workbench::new(
            Store::open(path).expect("store"),
            host,
            Config {
                scope: scope.to_string(),
                shell: crate::process::Shell::sh(),
                ..Config::default()
            },
        )
        .expect("workbench");
        let api = Api::new(wb.clone(), machine);
        let (link, computer) = (api.clone(), api.clone());
        let loops = vec![
            nexus_task::spawn(async move { link.run_device_link_until_shutdown().await }),
            nexus_task::spawn(async move { computer.run_computer_control_until_shutdown().await }),
        ];
        Desktop { wb, api, loops }
    }

    /// The app quits: its loops end.
    async fn close(self) {
        self.wb.shutdown().await;
        for running in self.loops {
            let _ = tokio::time::timeout(Duration::from_secs(20), running).await;
        }
    }

    /// A local session whose first turn ended.
    pub(super) async fn session(&self, text: &str, project: &str) -> String {
        let id = self.start(text, project).await;
        control_wait(&self.wb, &id, |events| turns(events) == 1).await;
        id
    }

    /// A local session whose first turn starts now.
    pub(super) async fn start(&self, text: &str, project: &str) -> String {
        let thread = self
            .wb
            .create_thread(crate::NewThread {
                name: None,
                project_id: project.to_string(),
                agent: SessionAgent::Claude,
                model: None,
                permission_mode: PermissionMode::Default,
                effort: None,
                via: Via::Nexus,
                provider: None,
                text: text.into(),
                images: vec![],
                worktree: None,
                parent: None,
                orchestration: false,
                fast: false,
            })
            .await
            .expect("a local session");
        thread.id
    }

    /// The desktop's word on the session server and on the organization, for a finding's detail.
    pub(super) fn serve_state(&self) -> String {
        let read = |key| self.wb.store().link_setting(key).ok().flatten();
        format!(
            "serve state {:?}, end-to-end {:?}",
            read(crate::device_link::serve::STATE_KEY),
            read(crate::device_link::serve::END_TO_END_KEY)
        )
    }

    pub(super) fn sync_id(&self, local: &str) -> Option<String> {
        Some(self.wb.store().sync_target(local).ok().flatten()?.sync_id)
    }

    /// Sealed sync passes until `local`'s sealed copy holds every local event. Its last seq there.
    pub(super) async fn sealed(&self, direct: &Client, local: &str) -> Option<i64> {
        let want = self.wb.events(local, 0).expect("events").len() as i64 - 1;
        within(60, || async {
            self.wb.sync_sessions_once().await;
            self.wb.inner.session_sync.lock().await.retry.clear();
            let sync_id = self.sync_id(local)?;
            let head = direct.get(&format!("/v1/threads/{sync_id}")).await.ok()?;
            head["lastSeq"].as_i64().filter(|last| *last >= want)
        })
        .await
    }
}

/// The stand-in agent: `fake-claude` in a folder above the test binary, or `NEXUS_SYNC_E2E_AGENT`.
fn fake_claude() -> PathBuf {
    let agent = std::env::var_os("NEXUS_SYNC_E2E_AGENT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let exe = std::env::current_exe().expect("test binary");
            exe.ancestors()
                .map(|folder| folder.join("fake-claude"))
                .find(|agent| agent.is_file())
                .unwrap_or_default()
        });
    assert!(
        agent.is_file(),
        "Build the fake agent with cargo build -p nexus-workbench --bins, or set NEXUS_SYNC_E2E_AGENT"
    );
    agent
}

/// The person's devices approve `device` from `approver`, as pairing the phone does: its keys come from the list.
async fn approve_listed(client: &Client, approver: (&str, &DeviceKey), device: &str) {
    let listed = client.get("/v1/devices").await.expect("devices");
    let row = listed["devices"]
        .as_array()
        .expect("devices")
        .iter()
        .find(|row| row["id"] == device)
        .expect("the phone is listed")
        .clone();
    let key = |name: &str| -> [u8; 32] { b64u(row[name].as_str().expect("key")).try_into().expect("32 bytes") };
    let message = e2e::approval_message(device, &key("encryptionKey"), &key("signingKey")).expect("message");
    client
        .post(
            &format!("/v1/devices/{device}/approve"),
            json!({ "approverDeviceId": approver.0, "signature": e2e::b64u(&approver.1.sign(&message)) }),
        )
        .await
        .expect("approve the phone");
}

/// One run: two Gateway copies, the person and their organization, the desktop with one project and a session from
/// before Remote control, and the paired phone.
pub(super) struct World {
    pub(super) setup: Setup,
    pub(super) found: Findings,
    pub(super) router: Router,
    copies: (Gateway, Gateway),
    pub(super) schema: String,
    pub(super) public: String,
    pub(super) api_key: String,
    /// The person's own client, as the web app and the sealed path use it.
    pub(super) direct: Client,
    pub(super) tenant: String,
    desktop_key: DeviceKey,
    desktop_device: String,
    desktop: Option<Desktop>,
    pub(super) project: String,
    pub(super) computer: String,
    /// The local session made before Remote control, and its sync id then.
    pub(super) hello: String,
    pub(super) hello_sync: String,
    /// The last seq of the hello session's sealed copy before Remote control.
    pub(super) sealed_last: i64,
    pub(super) phone: Phone,
    root: PathBuf,
    host: Arc<ControlHost>,
    machine: Arc<AgentMachine>,
    scope: String,
}

impl World {
    pub(super) async fn open(setup: Setup) -> World {
        let root = std::env::temp_dir().join(format!("nexus-session-server-e2e-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("repo")).expect("repo");
        std::fs::create_dir_all(root.join("memory")).expect("agent state");
        let ports = (free_port().await, free_port().await);
        let router = Router::start(ports.0, ports.1).await;
        let public = router.url();
        // Short: Gateway names its other schemas after this one, and Postgres cuts names at 63 bytes.
        let schema = format!("ss_e2e_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let copies = copies(&setup, &schema, &public, ports).await;

        let signup = Client::new(ClientOptions::new(&public))
            .post(
                "/v1/tenants",
                json!({"name": "Remote control", "email": "remote-control@e2e.example"}),
            )
            .await
            .expect("sign up");
        let api_key = signup["apiKey"].as_str().expect("api key").to_string();
        let direct = person(&public, &api_key);
        direct
            .put("/v1/orgs/settings", json!({"sessionContent": "user"}))
            .await
            .expect("content policy");
        let tenant = direct.get("/v1/tenants/me").await.expect("me")["tenant"]["id"]
            .as_str()
            .expect("tenant")
            .to_string();

        let desktop_key = DeviceKey::generate();
        let desktop_device = register(&direct, &desktop_key, "Desktop").await;
        let scope = format!("{public}|remote-control");
        let backend = Arc::new(
            GatewayBackend::connect(
                person(&public, &api_key),
                scope.clone(),
                DeviceKey::from_secret_bytes(&desktop_key.secret_bytes()),
                Arc::new(KeyStore::open(&root.join("keys.sqlite3")).expect("keys")),
                true,
            )
            .await
            .expect("backend"),
        );
        let agent = fake_claude();
        let host = Arc::new(ControlHost {
            backend,
            agent: agent.clone(),
            memory: root.join("memory"),
        });
        let machine = Arc::new(AgentMachine(agent, root.clone()));
        let desktop = Desktop::open(&root.join("workbench.sqlite3"), host.clone(), &scope, machine.clone());
        let project = desktop.wb.add_project(&root.join("repo")).expect("project").id;
        let computer = desktop.api.computer_info().await.expect("info").computer_id;

        let hello = desktop.session("Hello", &project).await;
        let sealed_last = desktop.sealed(&direct, &hello).await.expect("the sealed copy");
        let hello_sync = desktop.sync_id(&hello).expect("synced");

        let phone = Phone::start(&root.join("phone")).await;
        phone.op("init", json!({"gateway": public, "apiKey": api_key})).await;
        let phone_device = phone.op("register", json!({})).await["deviceId"]
            .as_str()
            .expect("the phone's device")
            .to_string();
        approve_listed(&direct, (&desktop_device, &desktop_key), &phone_device).await;

        World {
            setup,
            found: Findings::default(),
            router,
            copies,
            schema,
            public,
            api_key,
            direct,
            tenant,
            desktop_key,
            desktop_device,
            desktop: Some(desktop),
            project,
            computer,
            hello,
            hello_sync,
            sealed_last,
            phone,
            root,
            host,
            machine,
            scope,
        }
    }

    /// Gateway's record as the desktop reads it, with `x-nexus-serve: viewers-v1`: `{acceptedAt, endToEnd,
    /// viewersReady}`.
    pub(super) async fn desktop_record(&self) -> Option<Value> {
        let mut headers = proof(&self.public, "consent", "", &self.desktop_device, &self.desktop_key);
        let (name, value) = nexus_link::serve::CONTRACT_HEADER;
        headers.push((name.to_string(), value.to_string()));
        Client::new(ClientOptions {
            api_key: Some(self.api_key.clone()),
            headers,
            retry: false,
            ..ClientOptions::new(&self.public)
        })
        .get("/v1/computers/consent")
        .await
        .ok()
    }

    /// The desktop's `serve` request as a desktop from before the contract sends it: no `x-nexus-serve`.
    pub(super) async fn legacy_serve(&self) -> (u16, String) {
        let headers = proof(
            &self.public,
            "serve",
            &self.computer,
            &self.desktop_device,
            &self.desktop_key,
        );
        let client = Client::new(ClientOptions {
            api_key: Some(self.api_key.clone()),
            headers,
            retry: false,
            ..ClientOptions::new(&self.public)
        });
        outcome(&client.get(&format!("/v1/computers/{}/serve", self.computer)).await)
    }

    /// Another device of the person, approved by the desktop as pairing approves a phone. Its id.
    pub(super) async fn approved_device(&self, name: &str) -> String {
        let key = DeviceKey::generate();
        let id = register(&self.direct, &key, name).await;
        approve_listed(&self.direct, (&self.desktop_device, &self.desktop_key), &id).await;
        id
    }

    /// The desktop's own last word from Gateway on whether every phone reads the session server.
    pub(super) fn desktop_viewers_ready(&self) -> bool {
        self.desktop().wb.viewers_ready(self.host.backend.identity())
    }

    /// The desktop's client for `role`, with its device proof.
    pub(super) fn as_desktop(&self, role: &str) -> Client {
        signed(
            &self.public,
            &self.api_key,
            role,
            &self.desktop_device,
            &self.desktop_key,
        )
    }

    /// The sessions Gateway lists for the person, read as the desktop (`GET /v1/computers/sessions`).
    pub(super) async fn listed(&self) -> Option<Vec<Value>> {
        let page = self
            .as_desktop("live")
            .get("/v1/computers/sessions?limit=100")
            .await
            .ok()?;
        page["sessions"].as_array().cloned()
    }

    /// A session's events on Gateway, read as the desktop.
    pub(super) async fn events(&self, session: &str) -> nexus_client::Result<Value> {
        self.as_desktop("live")
            .get(&format!(
                "/v1/computers/{}/sessions/{session}/events?after=-1&limit=100",
                self.computer
            ))
            .await
    }

    pub(super) fn desktop(&self) -> &Desktop {
        self.desktop.as_ref().expect("the desktop is open")
    }

    /// The app quits, then starts again on the same store.
    pub(super) async fn restart_desktop(&mut self) {
        if let Some(open) = self.desktop.take() {
            open.close().await;
        }
        let path = self.root.join("workbench.sqlite3");
        self.desktop = Some(Desktop::open(
            &path,
            self.host.clone(),
            &self.scope,
            self.machine.clone(),
        ));
    }

    pub(super) async fn close(mut self) {
        self.phone.finish().await;
        if let Some(open) = self.desktop.take() {
            open.close().await;
        }
        let (mut a, mut b) = self.copies;
        a.stop().await;
        b.stop().await;
        let _ = std::fs::remove_dir_all(&self.root);
        self.found.assert_none();
    }
}
