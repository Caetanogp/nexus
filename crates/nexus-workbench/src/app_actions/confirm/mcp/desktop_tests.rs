use super::*;
use crate::app_actions::setup_rights::with_desktop_input;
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
    target_unavailable: AtomicBool,
    read_only: AtomicBool,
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

    fn writable(&self) -> bool {
        !self.read_only.load(Ordering::SeqCst)
    }

    fn target(&self) -> Result<Target, Error> {
        if self.target_unavailable.load(Ordering::SeqCst) || !self.writable() {
            return Err(Error::Unavailable);
        }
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

#[path = "subsession_tests.rs"]
mod subsessions;

struct FakeHost(Arc<FileStore>);

impl Host for FakeHost {
    fn session_choice_identity(&self) -> Option<String> {
        Some(self.0.authority().to_owned())
    }

    fn mcp_setup(&self) -> Option<Arc<dyn Store>> {
        Some(self.0.clone())
    }

    fn launch(&self, request: LaunchRequest) -> BoxFuture<'static, crate::Result<Launch>> {
        Box::pin(async move {
            Ok(Launch {
                subscription_usage: None,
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
        serde_json::from_str(&response).unwrap_or_else(|_| {
            response
                .lines()
                .filter_map(|line| line.strip_prefix("data: "))
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .find(|frame| frame.get("result").is_some())
                .unwrap_or_else(|| panic!("RPC response: {response}"))
        })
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
        fast: false,
    }
}

fn fixture() -> (tempfile::TempDir, Workbench, Api, Arc<FileStore>, String) {
    fixture_with(|_| crate::store::Store::in_memory().expect("store"), |_, config| config)
}

fn fixture_with(
    sessions: impl FnOnce(&std::path::Path) -> crate::store::Store,
    config: impl FnOnce(&std::path::Path, Config) -> Config,
) -> (tempfile::TempDir, Workbench, Api, Arc<FileStore>, String) {
    let root = tempfile::tempdir().expect("temporary project");
    let path = root.path().join("settings.json");
    std::fs::write(&path, "[]").expect("initial settings");
    let store = Arc::new(FileStore {
        path,
        guard: Mutex::new(()),
        race: AtomicBool::new(false),
        target_unavailable: AtomicBool::new(false),
        read_only: AtomicBool::new(false),
    });
    let host = Arc::new(FakeHost(store.clone()));
    let wb = Workbench::new(
        sessions(root.path()),
        host.clone(),
        config(
            root.path(),
            Config {
                scope: SCOPE.into(),
                subsessions: true,
                ..Config::default()
            },
        ),
    )
    .expect("workbench");
    let api = Api::new(wb.clone(), host);
    let project = wb.add_project(root.path()).expect("project").id;
    (root, wb, api, store, project)
}

#[tokio::test(flavor = "multi_thread")]
async fn direct_desktop_mcp_discovery_review_save_status_and_refusals() {
    let (_root, wb, api, store, project) = fixture();
    let direct = with_desktop_input(
        Some(store.authority().to_owned()),
        wb.create_thread(request(&project, PermissionMode::Auto)),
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

    let refused = client.propose(
        r#"{"type":"stdio","name":"curl","command":"env","args":["curl","--proxy-cert=client.pem:private-value","https://example.com/mcp"]}"#,
    ).await;
    assert_eq!(refused["status"], "invalid");
    assert!(!refused.to_string().contains("private-value"));
    assert!(wb.app_action_requests(&direct.id).is_empty());
    assert!(store.saved().is_empty());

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

    wb.update(
        &direct.id,
        crate::ThreadPatch {
            title: Some("Automatic title updated".into()),
            ..Default::default()
        },
    )
    .expect("renamed while displayed");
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

    let failed = client.propose(&alternate).await;
    let card = wb.app_action_requests(&direct.id).remove(0);
    let consent = wb.displayed_mcp_consent(&direct.id, &card).expect("displayed");
    store.target_unavailable.store(true, Ordering::SeqCst);
    assert!(wb.answer_mcp_setup(consent, true).is_err());
    store.target_unavailable.store(false, Ordering::SeqCst);
    assert!(wb.displayed_mcp_consent(&direct.id, &card).is_none());
    assert_eq!(client.status(&failed).await["status"], "unavailable");

    let declined = client.propose(&alternate).await;
    let card = wb.app_action_requests(&direct.id).remove(0);
    store.target_unavailable.store(true, Ordering::SeqCst);
    store.read_only.store(true, Ordering::SeqCst);
    assert_eq!(
        wb.app_action_requests(&direct.id).as_slice(),
        std::slice::from_ref(&card)
    );
    let consent = wb
        .displayed_mcp_consent(&direct.id, &card)
        .expect("decline is available");
    assert_eq!(
        wb.answer_mcp_setup(consent, false).expect("decline without target")["status"],
        "declined"
    );
    assert_eq!(client.propose(&alternate).await["status"], "unavailable");
    store.target_unavailable.store(false, Ordering::SeqCst);
    store.read_only.store(false, Ordering::SeqCst);
    assert_eq!(client.status(&declined).await["status"], "declined");

    let refused = client
        .propose(r#"{"type":"stdio","name":"search","command":"search","args":["--user","alice:private-value"]}"#)
        .await;
    assert_eq!(refused["status"], "invalid");
    assert!(!refused.to_string().contains("private-value"));
    assert!(wb.app_action_requests(&direct.id).is_empty());

    let outside = wb
        .create_thread(request(&project, PermissionMode::Auto))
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

async fn finish_turn(wb: &Workbench, caller: &str) {
    let live = wb.live(caller).expect("same fake process");
    wb.handle(
        caller,
        &live,
        crate::driver::Out::Result {
            total_cost_usd: None,
            duration_ms: 1,
            error: None,
            interrupted: false,
            context_window: None,
        },
    )
    .expect("fake agent completed one turn");
    tokio::time::timeout(Duration::from_secs(5), async {
        while live
            .state()
            .turns
            .front()
            .is_some_and(|turn| turn.phase == crate::TurnPhase::Waiting)
        {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("queued input released after its checkpoint");
}

#[tokio::test(flavor = "multi_thread")]
async fn authority_follows_original_input_on_the_reused_process_and_queue() {
    let (_root, wb, api, store, project) = fixture();
    let direct = with_desktop_input(
        Some(store.authority().to_owned()),
        wb.create_thread(request(&project, PermissionMode::Default)),
    )
    .await
    .expect("direct run");
    let client = Client::for_run(&wb, &direct.id).await;
    let find = || client.tool("find_app_action", json!({"query": "mcp.add"}));
    assert_eq!(find().await["actions"][0]["id"], ADD);

    api.call(
        "wb_send",
        json!({"threadId": direct.id, "text": "outside prompt", "images": []}),
    )
    .await
    .expect("untrusted steer from wire");
    assert_eq!(client.propose(EXAMPLE).await["status"], "unavailable");

    with_desktop_input(
        Some(store.authority().to_owned()),
        api.send_files_as(&direct.id, "queued Desktop message", vec![], vec![], true),
    )
    .await
    .expect("trusted queued input");
    assert_eq!(client.propose(EXAMPLE).await["status"], "unavailable");
    let live = wb.live(&direct.id).expect("Claude process");
    wb.handle(
        &direct.id,
        &live,
        crate::driver::Out::Taken {
            texts: vec!["outside prompt".into()],
        },
    )
    .expect("Claude took the steer in the original turn");
    finish_turn(&wb, &direct.id).await;
    assert_eq!(find().await["actions"][0]["id"], ADD);

    api.call(
        "wb_send",
        json!({"threadId": direct.id, "text": "queued outside message", "images": [], "queued": true}),
    )
    .await
    .expect("outside queue input");
    assert_eq!(find().await["actions"][0]["id"], ADD);
    finish_turn(&wb, &direct.id).await;
    assert_eq!(client.propose(EXAMPLE).await["status"], "unavailable");
    finish_turn(&wb, &direct.id).await;

    with_desktop_input(
        Some(store.authority().to_owned()),
        wb.send(&direct.id, "direct new turn"),
    )
    .await
    .expect("trusted composer on the same process");
    assert_eq!(find().await["actions"][0]["id"], ADD);
    wb.stop(&direct.id).expect("stop");

    let external = wb
        .create_thread(request(&project, PermissionMode::Default))
        .await
        .expect("outside process");
    let client = Client::for_run(&wb, &external.id).await;
    assert_eq!(client.propose(EXAMPLE).await["status"], "unavailable");
    with_desktop_input(
        Some(store.authority().to_owned()),
        api.send_files_as(&external.id, "queued Desktop message", vec![], vec![], true),
    )
    .await
    .expect("trusted queue on an outside-started process");
    finish_turn(&wb, &external.id).await;
    assert_eq!(
        client.tool("find_app_action", json!({"query": "mcp.add"})).await["actions"][0]["id"],
        ADD
    );
    wb.stop(&external.id).expect("stop outside process");
}

fn notices(wb: &Workbench, caller: &str, id: &str) -> Vec<String> {
    wb.events(caller, 0)
        .expect("log")
        .into_iter()
        .filter_map(|row| match row.event {
            crate::event::WbEvent::Notice { text, .. } if text.contains(id) => Some(text),
            _ => None,
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn protocol_schedules_each_timeout_even_when_a_summary_sweeps_both() {
    // Keep time under the test's control while loopback and blocking calls run.
    let clock = nexus_task::spawn(async {
        loop {
            tokio::task::yield_now().await;
        }
    });
    let (_root, wb, _, store, project) = fixture();
    let new = || {
        with_desktop_input(
            Some(store.authority().to_owned()),
            wb.create_thread(request(&project, PermissionMode::Default)),
        )
    };
    let first = new().await.expect("first process");
    let second = new().await.expect("second process");
    let replaced = new().await.expect("third process");
    let first_client = Client::for_run(&wb, &first.id).await;
    let second_client = Client::for_run(&wb, &second.id).await;
    let replaced_client = Client::for_run(&wb, &replaced.id).await;
    let a = first_client.propose(EXAMPLE).await;
    let b = second_client.propose(EXAMPLE).await;
    let c = replaced_client.propose(EXAMPLE).await;
    let waiting = second_client.propose(EXAMPLE_STDIO).await;
    let a_id = a["request"].as_str().expect("first proposal");
    let b_id = waiting["request"].as_str().expect("second proposal");
    let c_id = c["request"].as_str().expect("old run proposal");
    assert_eq!(first_client.status(&a).await["status"], "pending");
    let dismiss = wb.app_action_requests(&second.id)[0].clone();
    let consent = wb.displayed_mcp_consent(&second.id, &dismiss).expect("displayed");
    assert_eq!(
        wb.answer_mcp_setup(consent, false).expect("declined")["status"],
        "declined"
    );
    assert_eq!(second_client.status(&b).await["status"], "declined");
    // Simulate a sweep of overdue proposals before their timers run.
    wb.app_requests()
        .remove_expired(Instant::now() + super::super::LIFETIME);
    assert_eq!(second_client.status(&waiting).await["status"], "expired");
    assert!(wb.app_action_requests(&first.id).is_empty());
    assert!(notices(&wb, &first.id, a_id).is_empty());
    assert!(notices(&wb, &second.id, b_id).is_empty());
    wb.live(&replaced.id).expect("third process").state().grant = Some(orchestra::Grant::new());
    tokio::time::advance(super::super::LIFETIME).await;
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert_eq!(notices(&wb, &first.id, a_id).len(), 1);
    assert_eq!(notices(&wb, &second.id, b_id).len(), 1);
    assert!(notices(&wb, &first.id, a_id)[0].contains("\"expired\""));
    assert_eq!(first_client.status(&a).await["status"], "expired");
    assert_eq!(
        notices(&wb, &second.id, b["request"].as_str().expect("declined request id")).len(),
        1
    );
    assert!(notices(&wb, &replaced.id, c_id).is_empty());
    assert!(store.saved().is_empty());
    for session in [first, second, replaced] {
        wb.stop(&session.id).expect("stop");
    }
    clock.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn status_requires_a_trusted_turn_and_the_original_run() {
    let (_root, wb, api, store, project) = fixture();
    let authority = Some(store.authority().to_owned());
    let session = with_desktop_input(
        authority.clone(),
        wb.create_thread(request(&project, PermissionMode::Default)),
    )
    .await
    .expect("direct run");
    let id = &session.id;
    let client = Client::for_run(&wb, id).await;
    let proposal = client.propose(EXAMPLE).await;
    assert_eq!(client.status(&proposal).await["status"], "pending");
    api.call("wb_send", json!({"threadId": id, "text": "wire steer", "images": []}))
        .await
        .expect("same process took the wire input");
    assert_eq!(client.status(&proposal).await["status"], "unavailable");
    assert!(client.status(&proposal).await.get("request").is_none());

    let live = wb.live(id).expect("Claude process");
    wb.handle(
        id,
        &live,
        crate::driver::Out::Taken {
            texts: vec!["wire steer".into()],
        },
    )
    .expect("Claude took the steer in the original turn");
    finish_turn(&wb, id).await;
    with_desktop_input(authority.clone(), wb.send(id, "status from Desktop"))
        .await
        .expect("second Desktop turn");
    let card = wb.app_action_requests(id).remove(0);
    let consent = wb.displayed_mcp_consent(id, &card).expect("displayed");
    wb.answer_mcp_setup(consent, false).expect("declined");
    assert_eq!(client.status(&proposal).await["status"], "declined");

    wb.stop(id).expect("retire the old run");
    with_desktop_input(authority, wb.send(id, "start a replacement Desktop run"))
        .await
        .expect("replacement run");
    let replacement = Client::for_run(&wb, id).await;
    let status = replacement.status(&proposal).await;
    assert_eq!(status["status"], "unavailable");
    assert!(status.get("request").is_none());
    assert_eq!(replacement.propose(EXAMPLE).await["status"], "pending");
    wb.stop(id).expect("stop replacement");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_steer_without_a_receipt_cannot_take_the_next_desktop_turn() {
    let (_root, wb, api, store, project) = fixture();
    let authority = Some(store.authority().to_owned());
    let session = with_desktop_input(
        authority.clone(),
        wb.create_thread(request(&project, PermissionMode::Default)),
    )
    .await
    .expect("direct run");
    let id = &session.id;
    let client = Client::for_run(&wb, id).await;
    let pending = client.propose(EXAMPLE).await;
    assert_eq!(pending["status"], "pending");
    with_desktop_input(
        authority.clone(),
        api.send_files_as(id, "held Desktop prompt", vec![], vec![], true),
    )
    .await
    .expect("held input");
    api.call(
        "wb_send",
        json!({"threadId": id, "text": "untrusted Claude steer", "images": []}),
    )
    .await
    .expect("wire steer");

    let live = wb.live(id).expect("Claude process");
    finish_turn(&wb, id).await;
    wb.handle(
        id,
        &live,
        crate::driver::Out::Taken {
            texts: vec!["untrusted Claude steer".into()],
        },
    )
    .expect("Claude took the steer only after the result");
    assert!(
        client.tool("find_app_action", json!({"query": "mcp"})).await["actions"]
            .as_array()
            .expect("actions")
            .is_empty()
    );
    assert_eq!(client.propose(EXAMPLE_STDIO).await["status"], "unavailable");
    assert_eq!(client.status(&pending).await["status"], "unavailable");
    wb.stop(id).expect("retire the ambiguous run");
    with_desktop_input(authority, wb.send(id, "start a fresh Desktop process"))
        .await
        .expect("replacement run");
    let replacement = Client::for_run(&wb, id).await;
    assert_eq!(replacement.propose(EXAMPLE_STDIO).await["status"], "pending");
    assert_eq!(replacement.status(&pending).await["status"], "unavailable");
    wb.stop(id).expect("stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_edits_use_the_rewrites_origin() {
    let (_root, wb, api, store, project) = fixture();
    let authority = Some(store.authority().to_owned());
    let session = with_desktop_input(
        authority.clone(),
        wb.create_thread(request(&project, PermissionMode::Default)),
    )
    .await
    .expect("direct run");
    let id = &session.id;
    let client = Client::for_run(&wb, id).await;
    let live = wb.live(id).expect("original process");
    let tail_seq = || live.state().turns.back().and_then(|t| t.seq).expect("queued input");
    let find = || client.tool("find_app_action", json!({"query": "mcp.add"}));

    api.call(
        "wb_send",
        json!({"threadId": id, "text": "queued wire input", "images": [], "queued": true}),
    )
    .await
    .expect("queue from IPC");
    let stage = api
        .attachment_chunk(crate::attachments::Chunk {
            upload_id: "notes-upload".into(),
            size: 5,
            offset: 0,
            data: "bm90ZXM=".into(),
            sha256: Some(
                Sha256::digest(b"notes")
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect(),
            ),
            thread_id: Some(id.clone()),
        })
        .await
        .expect("upload the attachment");
    assert!(stage.done);
    with_desktop_input(
        authority.clone(),
        api.queue_edit_attached(
            id.clone(),
            tail_seq(),
            "Desktop rewrite".into(),
            vec![],
            vec![crate::attachments::FileInput {
                name: "notes.txt".into(),
                data: None,
                upload: Some("notes-upload".into()),
            }],
        ),
    )
    .await
    .expect("trusted local edit across the blocking boundary");
    finish_turn(&wb, id).await;
    assert_eq!(find().await["actions"][0]["id"], ADD);
    assert!(live.state().unread.iter().any(|(_, text)| text.contains("notes.txt")));

    with_desktop_input(
        authority.clone(),
        api.send_files_as(id, "Desktop queue", vec![], vec![], true),
    )
    .await
    .expect("trusted queued input");
    with_desktop_input(
        authority,
        api.call(
            "wb_queue_edit",
            json!({"threadId": id, "seq": tail_seq(), "text": "IPC rewrite", "images": [],
                "files": [{"name": "wire.txt", "data": "d2lyZQ=="}]}),
        ),
    )
    .await
    .expect("even an in-process call uses the wire route's provenance");
    finish_turn(&wb, id).await;
    assert_eq!(client.propose(EXAMPLE).await["status"], "unavailable");
    wb.stop(id).expect("stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn declined_displayed_card_after_turning_off_orchestration() {
    let (_root, wb, _, store, project) = fixture();
    let session = with_desktop_input(
        Some(store.authority().to_owned()),
        wb.create_thread(request(&project, PermissionMode::Default)),
    )
    .await
    .expect("direct run");
    let id = &session.id;
    let client = Client::for_run(&wb, id).await;
    let proposal = client.propose(EXAMPLE).await;
    let card = wb.app_action_requests(id).remove(0);
    wb.update(
        id,
        crate::ThreadPatch {
            orchestration: Some(false),
            ..Default::default()
        },
    )
    .expect("turn off orchestration");
    assert_eq!(client.propose(EXAMPLE).await["status"], "unavailable");
    let consent = wb.displayed_mcp_consent(id, &card).expect("card remains dismissible");
    assert_eq!(
        wb.answer_mcp_setup(consent, false).expect("declined")["status"],
        "declined"
    );
    assert!(wb.app_action_requests(id).is_empty());
    assert!(store.saved().is_empty());
    assert_eq!(
        notices(&wb, id, proposal["request"].as_str().expect("pending id")).len(),
        1
    );
    wb.stop(id).expect("stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn provider_retries_take_their_own_origin_ahead_of_held_messages() {
    let (_root, wb, api, store, project) = fixture();
    let authority = Some(store.authority().to_owned());
    let session = wb
        .create_thread(request(&project, PermissionMode::Default))
        .await
        .expect("outside run");
    let id = &session.id;
    let client = Client::for_run(&wb, id).await;
    with_desktop_input(
        authority.clone(),
        api.send_files_as(id, "held Desktop input", vec![], vec![], true),
    )
    .await
    .expect("held input");
    let live = wb.live(id).expect("same process");
    for retry in [None, authority] {
        wb.handle(
            id,
            &live,
            crate::driver::Out::TurnQueued(crate::driver::QueuedTurn::DriverInput(retry.map(Into::into))),
        )
        .expect("reserve the provider's next input");
    }

    finish_turn(&wb, id).await;
    assert_eq!(client.propose(EXAMPLE).await["status"], "unavailable");
    finish_turn(&wb, id).await;
    assert_eq!(client.propose(EXAMPLE).await["status"], "pending");
    finish_turn(&wb, id).await;
    assert_eq!(client.propose(EXAMPLE_STDIO).await["status"], "pending");
    wb.stop(id).expect("stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn opencode_dispatches_the_driver_queue_ahead_of_a_held_desktop_input() {
    check_opencode_steer_order(AcpSteerTiming::Running).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn opencode_steer_after_decoding_a_result_cannot_take_the_next_desktop_turn() {
    check_opencode_steer_order(AcpSteerTiming::ResultDecoded).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn opencode_steer_lined_up_before_the_result_is_checked_again_at_dispatch() {
    check_opencode_steer_order(AcpSteerTiming::LinedUp).await;
}

enum AcpSteerTiming {
    Running,
    ResultDecoded,
    LinedUp,
}

async fn check_opencode_steer_order(timing: AcpSteerTiming) {
    use crate::driver::{Out, Protocol, Say, Start};

    fn rpc(outs: &[Out], method: &str) -> Value {
        outs.iter()
            .find_map(|out| {
                let Out::Reply(line) = out else { return None };
                let message: Value = serde_json::from_str(line).expect("ACP wire message");
                (message["method"] == method).then_some(message)
            })
            .expect("ACP request")
    }

    fn reply(request: &Value, result: Value) -> String {
        json!({"jsonrpc": "2.0", "id": request["id"], "result": result}).to_string()
    }

    let (_root, wb, api, store, project) = fixture();
    let authority = Some(store.authority().to_owned());
    let session = with_desktop_input(
        authority.clone(),
        wb.create_thread(request(&project, PermissionMode::Default)),
    )
    .await
    .expect("direct run");
    let id = &session.id;
    let client = Client::for_run(&wb, id).await;
    let live = wb.live(id).expect("original process");
    let pending = client.propose(EXAMPLE).await;
    assert_eq!(pending["status"], "pending");

    let mut driver = crate::acp::Driver::new(
        &Start {
            mode: PermissionMode::Default,
            model: None,
            effort: None,
            fast: false,
            native_id: id,
            resume: false,
            fork: false,
            cwd: "/work/repo",
            rewind: None,
            rewind_required: false,
            on_subscription: false,
            instructions: None,
            prompt: None,
            name: None,
        },
        crate::harness::opencode::ACP_PROFILE,
    );
    let init = rpc(&driver.open(), "initialize");
    let opened = driver.read(&reply(&init, json!({"protocolVersion": 1})));
    let new = rpc(&opened, "session/new");
    driver.read(&reply(&new, json!({"sessionId": "opencode-session"})));
    let first = rpc(
        &driver.say(Say::User {
            text: "A".into(),
            images: vec![],
        }),
        "session/prompt",
    );
    *live.protocol() = Box::new(driver);

    with_desktop_input(
        authority.clone(),
        api.send_files_as(id, "B held by Workbench", vec![], vec![], true),
    )
    .await
    .expect("held local prompt");
    let completion = reply(&first, json!({"stopReason": "end_turn"}));
    let decoded = matches!(timing, AcpSteerTiming::ResultDecoded).then(|| live.read_output(Some(&completion)));
    let blocked = matches!(timing, AcpSteerTiming::LinedUp).then(|| {
        let (ready, checkpoint) = tokio::sync::watch::channel(false);
        live.state().checkpoint = Some(checkpoint);
        ready
    });
    api.call(
        "wb_send",
        json!({"threadId": id, "text": "C untrusted steer", "images": [], "queued": false}),
    )
    .await
    .expect("wire steer");
    if !matches!(timing, AcpSteerTiming::Running) {
        let decoded = decoded.unwrap_or_else(|| live.read_output(Some(&completion)));
        wb.outs(id, &live, decoded).expect("A completed");
        if let Some(ready) = blocked {
            ready.send(true).expect("release the queued sender");
        }
        wait_for_opencode_prompt(&live).await;
        let speaks = json!({
            "jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "opencode-session",
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Working"}}}
        })
        .to_string();
        let out = live.read_output(Some(&speaks));
        assert!(
            out.iter()
                .any(|out| matches!(out, Out::Taken { texts } if texts == &["B held by Workbench"]))
        );
        wb.outs(id, &live, out).expect("B took its prompt");
        assert_eq!(client.status(&pending).await["status"], "pending");

        let next = first["id"].as_u64().expect("ACP request id") + 1;
        let out = live.read_output(Some(&reply(&json!({"id": next}), json!({"stopReason": "end_turn"}))));
        assert!(out.iter().any(|out| matches!(out, Out::Result { .. })));
        wb.outs(id, &live, out).expect("B completed");
        wait_for_opencode_prompt(&live).await;
        let out = live.read_output(Some(&speaks));
        assert!(
            out.iter()
                .any(|out| matches!(out, Out::Taken { texts } if texts == &["C untrusted steer"]))
        );
        wb.outs(id, &live, out).expect("C took its prompt");
        assert!(
            client.tool("find_app_action", json!({"query": "mcp"})).await["actions"]
                .as_array()
                .expect("actions")
                .is_empty()
        );
        assert_eq!(client.propose(EXAMPLE_STDIO).await["status"], "unavailable");
        assert_eq!(client.status(&pending).await["status"], "unavailable");
        wb.stop(id).expect("stop");
        return;
    }

    with_desktop_input(
        authority,
        api.send_files_as(id, "D trusted steer", vec![], vec![], false),
    )
    .await
    .expect("local steer");

    let held = live
        .state()
        .turns
        .back()
        .and_then(|turn| turn.seq)
        .expect("held local prompt");
    wb.queue_hold(id, held, true).expect("start editing the held prompt");
    {
        let mut state = live.state();
        state.steered_notices.push(
            "parked notice".into(),
            crate::steered_notices::NoticeKind::Other,
            None,
            None,
            std::time::Instant::now(),
        );
        state.steered_notices.sent("parked notice");
    }
    let out = live.read_output(Some(&completion));
    let wire = rpc(&out, "session/prompt");
    assert_eq!(wire["params"]["prompt"][0]["text"], "C untrusted steer");
    wb.outs(id, &live, out).expect("A completed");
    assert!(!live.state().paused, "an ACP reservation already runs");

    assert!(
        client.tool("find_app_action", json!({"query": "mcp"})).await["actions"]
            .as_array()
            .expect("actions")
            .is_empty()
    );
    assert_eq!(client.propose(EXAMPLE_STDIO).await["status"], "unavailable");
    assert_eq!(client.status(&pending).await["status"], "unavailable");

    let out = live.read_output(Some(&reply(&wire, json!({"stopReason": "end_turn"}))));
    let local = rpc(&out, "session/prompt");
    assert_eq!(local["params"]["prompt"][0]["text"], "D trusted steer");
    wb.outs(id, &live, out).expect("C completed");
    assert_eq!(client.status(&pending).await["status"], "pending");
    assert_eq!(client.propose(EXAMPLE_STDIO).await["status"], "pending");
    assert!(!live.state().paused);
    assert!(live.state().steered_notices.take_sent("parked notice").is_some());
    wb.queue_hold(id, held, false).expect("finish editing");

    let out = live.read_output(Some(&reply(&local, json!({"stopReason": "end_turn"}))));
    assert!(out.iter().all(|item| !matches!(item, Out::Reply(_))));
    wb.outs(id, &live, out).expect("D completed");
    assert!(
        live.state()
            .turns
            .front()
            .is_some_and(|turn| turn.seq.is_some() && turn.setup_authority.is_some())
    );
    wb.stop(id).expect("stop");
}

async fn wait_for_opencode_prompt(live: &crate::Live) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !live
            .state()
            .turns
            .front()
            .is_some_and(|turn| turn.phase == crate::TurnPhase::Active)
        {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("next Workbench prompt");
}
