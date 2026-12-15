use super::*;
use crate::{
    Config, Emit, Host, Launch, LaunchRequest, NewThread, ProcessEnd,
    api::{AgentInfo, Api, Machine},
    event::{SessionAgent, Usage, Via},
    mcp_servers::{McpServer, SessionMcp},
    process::Spawn,
};
use futures::future::BoxFuture;
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const SCOPE: &str = "gateway|personal";

struct FileStore {
    path: PathBuf,
    guard: Mutex<()>,
    race: AtomicBool,
}

impl FileStore {
    fn snapshot(&self, bytes: &[u8]) -> Target {
        Target {
            account: self.authority().into(),
            device: "device-1".into(),
            scope: SCOPE.into(),
            device_label: "Laptop".into(),
            scope_label: "Personal".into(),
            revision: Revision::from(<[u8; 32]>::from(Sha256::digest(bytes))),
        }
    }

    fn bytes(&self) -> Vec<u8> {
        std::fs::read(&self.path).expect("fixture file")
    }

    fn saved(&self) -> Vec<McpServer> {
        serde_json::from_slice(&self.bytes()).expect("server definitions")
    }
}

impl Store for FileStore {
    fn authority(&self) -> &str {
        "account-1"
    }

    fn is_current(&self, account: &str, scope: &str) -> bool {
        account == self.authority() && scope == SCOPE
    }

    fn target(&self) -> Result<Target, Error> {
        Ok(self.snapshot(&self.bytes()))
    }

    fn validate_add(&self, definition: &Definition) -> Result<(), Error> {
        if self
            .saved()
            .iter()
            .any(|server| server.name.eq_ignore_ascii_case(&definition.name))
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    fn save_disabled(
        &self,
        definition: &Definition,
        recheck: &mut dyn FnMut(Target) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let _held = self.guard.lock().expect("settings lock");
        if self.race.swap(false, Ordering::SeqCst) {
            let bytes = self.bytes();
            let mut revised = bytes;
            revised.push(b' ');
            std::fs::write(&self.path, revised).expect("concurrent settings update");
        }
        self.validate_add(definition)?;
        recheck(self.snapshot(&self.bytes()))?;
        let mut saved = self.saved();
        saved.push(definition.disabled_server());
        std::fs::write(&self.path, serde_json::to_vec(&saved).expect("encode settings")).expect("commit");
        Ok(())
    }
}

struct FakeHost(Arc<FileStore>);

impl Host for FakeHost {
    fn mcp_setup(&self) -> Option<Arc<dyn Store>> {
        Some(self.0.clone())
    }

    fn launch(&self, request: LaunchRequest) -> BoxFuture<'static, crate::Result<Launch>> {
        Box::pin(async move {
            Ok(Launch {
                spawn: Spawn {
                    program: "/bin/sh".into(),
                    args: vec!["-c".into(), "while IFS= read -r row; do :; done".into()],
                    env: Default::default(),
                    cwd: request.cwd,
                },
                nexus_session: None,
                attribution: None,
                local_run: None,
                local_provider: None,
                model: None,
                session_mcp: SessionMcp::default(),
            })
        })
    }

    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }

    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }

    fn emit(&self, _: Emit) {}
}

impl Machine for FakeHost {
    fn tool_path(&self) -> String {
        String::new()
    }
    fn home(&self) -> crate::Result<PathBuf> {
        Ok(self.0.path.parent().expect("fixture folder").into())
    }
    fn agent(&self, _: SessionAgent) -> AgentInfo {
        panic!("test uses only the fake process")
    }
    fn subscriptions_allowed(&self) -> BoxFuture<'static, bool> {
        Box::pin(async { false })
    }
}

struct Client {
    http: reqwest::Client,
    url: String,
    token: String,
}

impl Client {
    async fn for_run(wb: &Workbench, caller: &str) -> Self {
        nexus_client::install_tls();
        let grant = wb
            .live(caller)
            .expect("fake process is live")
            .state()
            .grant
            .clone()
            .expect("grant");
        let port = wb.orchestra().await.expect("loopback listener");
        Self {
            http: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .expect("fake client"),
            url: format!("http://127.0.0.1:{port}/mcp/{}", grant.agent_id),
            token: grant.token,
        }
    }

    async fn rpc(&self, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let response = self
            .http
            .post(&self.url)
            .bearer_auth(&self.token)
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .expect("local request")
            .error_for_status()
            .expect("successful HTTP response")
            .text()
            .await
            .expect("response body");
        serde_json::from_str(&response).expect("RPC response")
    }

    async fn tool(&self, name: &str, args: Value) -> Value {
        let response = self.rpc("tools/call", json!({"name": name, "arguments": args})).await;
        let text = response["result"]["content"][0]["text"]
            .as_str()
            .expect("tool response");
        serde_json::from_str(text).expect("response JSON")
    }

    async fn propose(&self, definition: &str) -> Value {
        self.tool("do_app_action", json!({"id": ADD, "args": {"definition": definition}}))
            .await
    }

    async fn status(&self, proposed: &Value) -> Value {
        self.tool(
            "do_app_action",
            json!({"id": STATUS, "args": {"request": proposed["request"]}}),
        )
        .await
    }
}

fn request(project: &str, mode: PermissionMode) -> NewThread {
    NewThread {
        project_id: project.into(),
        agent: SessionAgent::Claude,
        model: None,
        permission_mode: mode,
        effort: None,
        via: Via::Nexus,
        provider: None,
        text: "Add a personal MCP server for docs".into(),
        images: Vec::new(),
        worktree: None,
        parent: None,
        orchestration: true,
        name: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn direct_desktop_mcp_discovery_review_save_status_and_refusals() {
    let root = tempfile::tempdir().expect("temporary project");
    let path = root.path().join("settings.json");
    std::fs::write(&path, "[]").expect("initial settings");
    let store = Arc::new(FileStore {
        path,
        guard: Mutex::new(()),
        race: AtomicBool::new(false),
    });
    let host = Arc::new(FakeHost(store.clone()));
    let wb = Workbench::new(
        crate::store::Store::in_memory().expect("store"),
        host.clone(),
        Config {
            scope: SCOPE.into(),
            subsessions: true,
            ..Config::default()
        },
    )
    .expect("workbench");
    let api = Api::new(wb.clone(), host);
    let project = wb.add_project(root.path()).expect("project");
    let direct = with_desktop_input(
        Some(store.authority().to_owned()),
        wb.create_thread(request(&project.id, PermissionMode::Auto)),
    )
    .await
    .expect("direct run");
    let client = Client::for_run(&wb, &direct.id).await;
    let init = client.rpc("initialize", json!({})).await;
    assert!(
        init["result"]["instructions"]
            .as_str()
            .expect("instructions")
            .contains(ADD)
    );
    let found = client
        .tool("find_app_action", json!({"query": "add a personal MCP server"}))
        .await;
    assert_eq!(found["actions"][0]["id"], ADD);
    assert_eq!(client.propose(r#"{"type":"http","name":"docs","url":"https://example.com/mcp","headers":{"Authorization":"test-value"}}"#).await["status"], "invalid");

    let proposal = client.propose(EXAMPLE).await;
    assert_eq!(proposal["status"], "pending");
    assert_eq!(client.status(&proposal).await["status"], "pending");
    assert!(store.saved().is_empty());
    let card = wb.app_action_requests(&direct.id).remove(0);
    assert_eq!(card.id, proposal["request"]);
    assert!(card.detail.contains("\"https://example.com/mcp\""));
    assert!(card.detail.contains("Authorization"));
    assert!(card.question.contains("disabled"));
    assert!(
        api.call(
            "wb_app_action_answer",
            json!({"threadId": direct.id, "requestId": card.id, "approve": true})
        )
        .await
        .is_err()
    );
    assert_eq!(
        api.call("wb_app_action", json!({"id": ADD, "client": "outside"}))
            .await
            .expect("status")["status"],
        "unavailable"
    );
    assert!(wb.displayed_mcp_consent("another-session", &card).is_none());
    let mut changed = card.clone();
    changed.detail.push('!');
    assert!(wb.displayed_mcp_consent(&direct.id, &changed).is_none());
    let consent = wb
        .displayed_mcp_consent(&direct.id, &card)
        .expect("exact displayed card");
    let replay = wb.displayed_mcp_consent(&direct.id, &card).expect("duplicate delivery");
    assert_eq!(wb.answer_mcp_setup(consent, true).expect("saved")["status"], "applied");
    assert!(wb.answer_mcp_setup(replay, true).is_err());
    assert_eq!(client.status(&proposal).await["status"], "applied");
    let saved = store.saved();
    assert_eq!(saved.len(), 1);
    assert!(!saved[0].enabled);
    assert_eq!(saved[0].url.as_deref(), Some("https://example.com/mcp"));
    assert_eq!(saved[0].secrets, ["Authorization"]);

    let alternate = EXAMPLE_STDIO.replace("\"docs\"", "\"search\"");
    let pending = client.propose(&alternate).await;
    let card = wb.app_action_requests(&direct.id).remove(0);
    assert!(card.detail.contains("\"local-docs\""));
    let consent = wb.displayed_mcp_consent(&direct.id, &card).expect("displayed");
    assert_eq!(
        wb.answer_mcp_setup(consent, false).expect("declined")["status"],
        "declined"
    );
    assert_eq!(client.status(&pending).await["status"], "declined");

    let pending = client.propose(&alternate).await;
    let consent = wb
        .displayed_mcp_consent(&direct.id, &wb.app_action_requests(&direct.id)[0])
        .expect("displayed");
    store.race.store(true, Ordering::SeqCst);
    assert!(wb.answer_mcp_setup(consent, true).is_err());
    assert_eq!(client.status(&pending).await["status"], "conflict");
    assert_eq!(store.saved().len(), 1);

    let outside = wb
        .create_thread(request(&project.id, PermissionMode::Auto))
        .await
        .expect("non-Desktop run");
    let non_desktop = Client::for_run(&wb, &outside.id).await;
    let found = non_desktop.tool("find_app_action", json!({"query": "mcp.add"})).await;
    assert!(
        !found["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .any(|action| action["id"] == ADD)
    );
    assert_eq!(non_desktop.propose(&alternate).await["status"], "unavailable");

    let pending = client.propose(&alternate).await;
    assert_eq!(pending["status"], "pending");
    let consent = wb
        .displayed_mcp_consent(&direct.id, &wb.app_action_requests(&direct.id)[0])
        .expect("displayed");
    wb.update(
        &direct.id,
        crate::ThreadPatch {
            permission_mode: Some(PermissionMode::Plan),
            ..Default::default()
        },
    )
    .expect("plan");
    assert!(wb.answer_mcp_setup(consent, true).is_err());
    assert_eq!(client.propose(&alternate).await["status"], "unavailable");
    assert_eq!(store.saved().len(), 1);
    wb.stop(&direct.id).expect("stop fake process");
    wb.stop(&outside.id).expect("stop fake process");
}

#[test]
fn raw_proposals_are_removed_from_tool_events() {
    let mut event = crate::event::WbEvent::Tool {
        id: "tool".into(),
        name: "mcp__nexus_app__do_app_action".into(),
        input: json!({"id": ADD, "args": {"definition": "test-value"}}),
        parent: None,
    };
    crate::orchestra::redact_arguments(&mut event);
    let crate::event::WbEvent::Tool { input, .. } = event else {
        panic!("tool")
    };
    assert_eq!(input, json!({"id": ADD}));
}
