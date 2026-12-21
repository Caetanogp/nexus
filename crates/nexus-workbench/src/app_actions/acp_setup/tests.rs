use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use futures::future::BoxFuture;

use super::*;
use crate::acp_profile::Profile;
use crate::driver::{Out, Protocol, Say};
use crate::event::{ThreadSummary, Usage, WbEvent};
use crate::mcp_servers::SessionMcp;
use crate::process::Spawn;
use crate::store::Store;
use crate::{Config, Emit, Host, Input, Launch, LaunchRequest, ProcessEnd, Result};

const SCOPE: &str = "gateway|personal";
const CALLER: &str = "lead";
const COMPOSER: &str = "fixture-composer";
const QUERY: &str = "Help me set up my own custom ACP coding agent";

struct Draft {
    owner: Arc<Owner>,
    status: Outcome,
}

struct ReviewQueue {
    authority: Mutex<Option<Authority>>,
    draft: Mutex<Option<Draft>>,
    before_admission: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl ReviewQueue {
    fn decide(&self, status: Outcome) {
        let authority = self.authority().expect("current authority");
        let owner = self
            .draft
            .lock()
            .expect("queue")
            .as_ref()
            .expect("proposal")
            .owner
            .clone();
        let accepted = owner
            .authorize_if_current(&authority, || {
                let current = self.authority.try_lock().ok()?;
                if !current.as_ref()?.same_epoch(&authority) {
                    return None;
                }
                let slot = self.draft.try_lock().ok()?;
                let draft = slot.as_ref().filter(|draft| Arc::ptr_eq(&draft.owner, &owner))?;
                Some(draft.owner.clone())
            })
            .flatten()
            .expect("accept current review");

        let current = self.authority.lock().expect("authority");
        assert!(current.as_ref().expect("authority").same_epoch(&authority));
        let mut slot = self.draft.lock().expect("queue");
        let draft = slot
            .as_mut()
            .filter(|draft| Arc::ptr_eq(&draft.owner, &accepted))
            .expect("same draft");
        draft.status = status;
    }
}

impl Review for ReviewQueue {
    fn authority(&self) -> Option<Authority> {
        self.authority.lock().expect("authority").clone()
    }

    fn propose(&self, submission: Submission, _proposal: Proposal) -> Outcome {
        let Some(authority) = self.authority() else {
            return Outcome::Unavailable;
        };
        if let Some(before_admission) = self.before_admission.lock().expect("admission callback").take() {
            before_admission();
        }
        submission.admit(&authority, |owner| {
            let Ok(current) = self.authority.try_lock() else {
                return Outcome::Unavailable;
            };
            if !current.as_ref().is_some_and(|current| {
                authority.same_epoch(current) && authority.composer_authority == current.composer_authority
            }) {
                return Outcome::Unavailable;
            }
            let Ok(mut slot) = self.draft.try_lock() else {
                return Outcome::Unavailable;
            };
            if slot.as_ref().is_some_and(|draft| draft.status == Outcome::Pending) {
                return Outcome::Conflict;
            }
            *slot = Some(Draft {
                owner: Arc::new(owner),
                status: Outcome::Pending,
            });
            Outcome::Pending
        })
    }

    fn status(&self, owner: Owner) -> Outcome {
        let Some(authority) = self.authority() else {
            return Outcome::Unavailable;
        };
        if !owner.is_current(&authority) {
            return Outcome::Unavailable;
        }
        let current = self.authority.lock().expect("authority");
        if !current.as_ref().is_some_and(|current| authority.same_epoch(current)) {
            return Outcome::Unavailable;
        }
        self.draft
            .lock()
            .expect("queue")
            .as_ref()
            .filter(|draft| {
                draft.owner.session_id() == owner.session_id()
                    && draft.owner.run_id() == owner.run_id()
                    && draft.owner.authority().same_epoch(owner.authority())
            })
            .map_or(Outcome::Unavailable, |draft| draft.status)
    }
}

struct Desktop {
    queue: Arc<ReviewQueue>,
    surface: AtomicBool,
    remote: AtomicBool,
    choice_identity: Mutex<String>,
}

impl Host for Desktop {
    fn acp_setup(&self) -> Option<Arc<dyn Review>> {
        self.surface.load(Ordering::SeqCst).then(|| self.queue.clone() as _)
    }

    fn local_acp_profiles(&self) -> Result<Value> {
        Ok(json!({"profiles": []}))
    }

    fn session_choice_identity(&self) -> Option<String> {
        Some(self.choice_identity.lock().expect("choice identity").clone())
    }

    fn cloud_session(&self, _: &str) -> Option<String> {
        self.remote.load(Ordering::SeqCst).then(|| "cs_fixture".into())
    }

    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        panic!("ACP setup must not launch an agent")
    }

    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }

    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }

    fn emit(&self, _: Emit) {}
}

struct Silent(Arc<AtomicUsize>);
impl Protocol for Silent {
    fn open(&mut self) -> Vec<Out> {
        vec![]
    }
    fn say_with_seq(&mut self, _: Say, _seq: Option<i64>) -> Vec<Out> {
        self.0.fetch_add(1, Ordering::SeqCst);
        vec![]
    }
    fn read(&mut self, _: &str) -> Vec<Out> {
        vec![]
    }
}

struct Fixture {
    wb: Workbench,
    host: Arc<Desktop>,
    root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("project folder");
        let store = Store::in_memory().expect("fixture store");
        let project = store.add_project(root.path(), 1).expect("fixture project");
        let summary: ThreadSummary = serde_json::from_value(json!({
            "id": CALLER, "projectId": project.id, "title": "Lead", "agent": "claude",
            "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0,
            "nexusSessions": [], "createdAt": 1, "updatedAt": 1, "archived": false, "orchestration": true
        }))
        .expect("fixture session");
        store
            .insert_thread(&ThreadRecord {
                summary,
                native_id: "native".into(),
                native_started: false,
                scope: SCOPE.into(),
                fork_from: None,
                seed: None,
                automatic_title: false,
                delivered_seq: 0,
                halt: None,
            })
            .expect("insert session");
        let host = Arc::new(Desktop {
            queue: Arc::new(ReviewQueue {
                authority: Mutex::new(Some(Authority {
                    scope: SCOPE.into(),
                    local_scope: LocalScope {
                        installation: Uuid::new_v4(),
                        user: Uuid::new_v4(),
                    },
                    epoch: Uuid::new_v4(),
                    composer_authority: Some(COMPOSER.into()),
                })),
                draft: Mutex::new(None),
                before_admission: Mutex::new(None),
            }),
            surface: AtomicBool::new(true),
            remote: AtomicBool::new(false),
            choice_identity: Mutex::new("fixture-account".into()),
        });
        let wb = Workbench::new(
            store,
            host.clone(),
            Config {
                scope: SCOPE.into(),
                ..Config::default()
            },
        )
        .expect("workbench");
        Self { wb, host, root }
    }

    async fn direct_turn(&self) {
        setup_rights::with_desktop_input(Some(COMPOSER.into()), self.wb.send(CALLER, "Set up a custom ACP agent"))
            .await
            .expect("direct composer turn");
    }

    async fn finish_turn(&self) {
        let live = self.wb.live(CALLER).expect("live run");
        self.wb
            .handle(
                CALLER,
                &live,
                Out::Result {
                    total_cost_usd: None,
                    duration_ms: 1,
                    error: None,
                    interrupted: false,
                    context_window: None,
                },
            )
            .expect("agent result");
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while live
                .state()
                .turns
                .front()
                .is_some_and(|turn| turn.phase == TurnPhase::Waiting)
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("queued turn leaves Waiting");
    }

    async fn arm(&self) -> Client {
        nexus_client::install_tls();
        let record = self.wb.record(CALLER).expect("caller");
        let prompts = Arc::new(AtomicUsize::new(0));
        let (live, input) = crate::test_live::test_live(Silent(prompts.clone()));
        self.wb
            .inner
            .live
            .lock()
            .expect("live registry")
            .insert(CALLER.into(), live.clone());
        let mut spawn = Spawn {
            program: "fixture-unused".into(),
            cwd: self.root.path().into(),
            args: vec![],
            env: Default::default(),
        };
        self.wb
            .arm(&record, &live, &mut spawn, &mut SessionMcp::default())
            .await;
        let grant = live.state().grant.clone().expect("run grant");
        let port = self.wb.orchestra().await.expect("loopback listener");
        Client {
            http: reqwest::Client::builder()
                .no_proxy()
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .expect("loopback client"),
            url: format!("http://127.0.0.1:{port}/mcp/{}", grant.agent_id),
            token: grant.token,
            input,
            prompts,
        }
    }
}

struct Client {
    http: reqwest::Client,
    url: String,
    token: String,
    input: tokio::sync::mpsc::UnboundedReceiver<Input>,
    prompts: Arc<AtomicUsize>,
}

impl Client {
    async fn request(&self, method: &str, params: Value) -> reqwest::Response {
        self.http
            .post(&self.url)
            .bearer_auth(&self.token)
            .header("content-type", "application/json")
            .body(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string())
            .send()
            .await
            .expect("loopback request")
    }

    async fn rpc(&self, method: &str, params: Value) -> Value {
        let bytes = self
            .request(method, params)
            .await
            .error_for_status()
            .expect("HTTP response")
            .bytes()
            .await
            .expect("response bytes");
        serde_json::from_slice(&bytes).expect("RPC response")
    }

    async fn call(&self, name: &str, arguments: Value) -> Value {
        let body = self
            .rpc("tools/call", json!({"name": name, "arguments": arguments}))
            .await;
        let text = body["result"]["content"][0]["text"].as_str().expect("tool response");
        serde_json::from_str(text).expect("response JSON")
    }

    async fn find(&self, query: &str) -> Value {
        self.call("find_app_action", json!({"query": query})).await
    }

    async fn action(&self, id: &str, args: Value) -> Value {
        self.call("do_app_action", json!({"id": id, "args": args})).await
    }
}

fn assert_status(response: Value, status: &str) {
    assert_eq!(response["status"], status, "{response}");
    assert_eq!(response.as_object().expect("status object").len(), 2);
    assert!(response["message"].is_string());
}

#[tokio::test]
async fn acp_setup_discovers_help_and_routes_review_outcomes_over_mcp() {
    let fixture = Fixture::new();
    let mut client = fixture.arm().await;
    fixture.direct_turn().await;
    assert_eq!(client.prompts.load(Ordering::SeqCst), 1);
    let init = client.rpc("initialize", json!({})).await;
    let instructions = init["result"]["instructions"].as_str().expect("instructions");
    let app = instructions
        .find("To change the Nexus app")
        .expect("existing app guidance");
    let acp = instructions.find(HELP).expect("ACP help guidance");
    assert!(app < acp);
    let tools = client.rpc("tools/list", json!({})).await;
    assert!(
        tools["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .any(|tool| tool["name"] == "find_app_action")
    );

    let found = client.find(QUERY).await;
    assert_eq!(found["actions"][0]["id"], HELP);
    let add = client.find("Add a custom ACP agent profile").await;
    assert_eq!(add["actions"][0]["id"], PROPOSE);

    let help = client.action(HELP, json!({})).await;
    assert_eq!(help["status"], "done");
    let example = help["example"].as_str().expect("help example");
    validate(example).expect("production validator accepts help example");

    let status = client.call("do_app_action", json!({"id": STATUS})).await;
    assert_eq!(status["message"], "No custom ACP proposal is available to this run.");
    assert_status(status, "unavailable");
    assert!(fixture.host.queue.draft.lock().expect("queue").is_none());

    let mut invalid_profile: Value = serde_json::from_str(example).expect("profile text");
    invalid_profile["env"] = json!(["ACP_KEY=fixture-private-value"]);
    let invalid = client
        .action(PROPOSE, json!({"profile": invalid_profile.to_string()}))
        .await;
    assert!(!invalid.to_string().contains("fixture-private-value"));
    assert_status(invalid, "invalid");
    assert_status(
        client
            .action(PROPOSE, json!({"profile": example, "approve": true}))
            .await,
        "invalid",
    );
    assert!(fixture.host.queue.draft.lock().expect("queue").is_none());

    let mut profile: Value = serde_json::from_str(example).expect("profile text");
    profile["args"] = json!(["--model=fixture-raw-argument"]);
    assert!(profile.get("env").is_none());
    assert!(
        help["guidance"]
            .as_array()
            .expect("setup guidance must be an array")
            .contains(&json!(ENV_GUIDANCE))
    );
    let mut needs_env = profile.clone();
    needs_env["env"] = json!(["ACP_KEY"]);
    let portable = needs_env.to_string();
    validate(&portable).expect("portable profiles still support environment names");
    let refused = client.action(PROPOSE, json!({"profile": portable})).await;
    assert_eq!(refused, json!({"status": "invalid", "message": ENV_GUIDANCE}));
    assert!(fixture.host.queue.draft.lock().expect("queue").is_none());
    assert_status(client.action(STATUS, json!({})).await, "unavailable");

    let args = json!({"profile": profile.to_string()});
    let pending = client.action(PROPOSE, args.clone()).await;
    assert!(!pending.to_string().contains("fixture-raw-argument"));
    assert_status(pending, "pending");
    assert_status(client.action(PROPOSE, args.clone()).await, "conflict");
    assert_status(client.action(STATUS, json!({})).await, "pending");
    assert!(fixture.wb.app_action_requests(CALLER).is_empty());
    assert!(fixture.wb.answer_app_action(CALLER, "guessed-handle", true).is_err());

    fixture.host.queue.decide(Outcome::Declined);
    assert_status(client.action(STATUS, json!({})).await, "declined");
    assert_status(client.action(PROPOSE, args).await, "pending");
    fixture.host.queue.decide(Outcome::Applied);
    let applied = client.action(STATUS, json!({})).await;
    assert!(
        applied["message"]
            .as_str()
            .expect("message")
            .contains("Launch is a separate step")
    );
    assert_status(applied, "applied");
    assert!(client.input.try_recv().is_err());
    assert_eq!(client.prompts.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn acp_setup_rejects_positional_and_null_arguments_over_mcp() {
    let fixture = Fixture::new();
    let client = fixture.arm().await;
    fixture.direct_turn().await;
    assert_status(client.action(PROPOSE, json!([EXAMPLE])).await, "invalid");
    for id in [HELP, STATUS] {
        assert_status(client.action(id, json!([])).await, "invalid");
        assert_status(client.action(id, Value::Null).await, "invalid");
    }
    assert!(fixture.host.queue.draft.lock().expect("queue").is_none());
}

#[tokio::test]
async fn acp_setup_refuses_profiles_that_exceed_the_limit_after_normalization() {
    let fixture = Fixture::new();
    let client = fixture.arm().await;
    fixture.direct_turn().await;
    let help = client.action(HELP, json!({})).await;
    let example = help["example"].as_str().expect("help example");
    let mut profile: Value = serde_json::from_str(example).expect("profile JSON");
    profile["args"] = json!([""]);
    let padding = 64 * 1024 - profile.to_string().len();
    profile["args"] = json!(["x".repeat(padding)]);
    let profile = profile.to_string();
    Profile::parse(&profile).expect("input fits before adding defaults");
    assert_status(client.action(PROPOSE, json!({"profile": profile})).await, "invalid");
    assert!(fixture.host.queue.draft.lock().expect("queue").is_none());
}

async fn assert_hidden(client: &Client) {
    let init = client.rpc("initialize", json!({})).await;
    assert!(
        !init["result"]["instructions"]
            .as_str()
            .expect("instructions")
            .contains(HELP)
    );
    let result = client.find(QUERY).await;
    assert!(
        result["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .all(|action| !matches!(action["id"].as_str(), Some(HELP | PROPOSE | STATUS)))
    );
    assert_status(client.action(HELP, json!({})).await, "unavailable");
    assert_status(client.action(PROPOSE, json!({"profile": EXAMPLE})).await, "unavailable");
    assert_status(client.action(STATUS, json!({})).await, "unavailable");
}

#[tokio::test]
async fn acp_setup_profile_discovery_and_execution_use_the_same_gate() {
    let fixture = Fixture::new();
    let client = fixture.arm().await;
    for remote in [false, true] {
        fixture.host.remote.store(remote, Ordering::SeqCst);
        let found = client.find(LIST_PROFILES).await;
        let visible = found["actions"]
            .as_array()
            .expect("action list")
            .iter()
            .any(|action| action["id"] == LIST_PROFILES);
        assert_eq!(visible, !remote);
        let response = client.action(LIST_PROFILES, json!({})).await;
        if remote {
            assert_status(response, "unavailable");
        } else {
            assert_eq!(response["result"]["profiles"], json!([]));
        }
    }
}

#[tokio::test]
async fn acp_setup_refuses_unavailable_and_policy_blocked_origins() {
    let fixture = Fixture::new();
    let client = fixture.arm().await;
    fixture.host.surface.store(false, Ordering::SeqCst);
    assert_hidden(&client).await;
    fixture.host.surface.store(true, Ordering::SeqCst);
    fixture.host.remote.store(true, Ordering::SeqCst);
    assert_hidden(&client).await;
    fixture.host.remote.store(false, Ordering::SeqCst);
    let authority = fixture.host.queue.authority.lock().expect("authority").take();
    assert_hidden(&client).await;
    *fixture.host.queue.authority.lock().expect("authority") = authority;

    let mut record = fixture.wb.record(CALLER).expect("session");
    record.summary.permission_mode = PermissionMode::Plan;
    fixture.wb.store().save_thread(&record).expect("enter Plan mode");
    assert_hidden(&client).await;
    record.summary.permission_mode = PermissionMode::Default;
    record.summary.parent_thread_id = Some("parent".into());
    fixture
        .wb
        .store()
        .save_thread(&record)
        .expect("session now has a parent");
    assert_hidden(&client).await;

    record.summary.parent_thread_id = None;
    record.summary.agent = SessionAgent::Acp;
    assert!(
        !eligible(&record),
        "custom callers cannot use these actions even with app tools"
    );
    assert!(
        crate::app_actions::find_outside(Some(QUERY))
            .iter()
            .all(|action| !matches!(action.id, HELP | PROPOSE | STATUS))
    );
    assert_status(
        fixture
            .wb
            .run_app_action_outside("outside", PROPOSE, &json!({"profile": EXAMPLE}))
            .expect("outside status"),
        "unavailable",
    );
    assert!(fixture.host.queue.draft.lock().expect("queue").is_none());
}

#[tokio::test]
async fn acp_setup_status_cannot_cross_owner_epochs_or_replacement_runs() {
    let fixture = Fixture::new();
    let client = fixture.arm().await;
    fixture.direct_turn().await;
    let args = json!({"profile": EXAMPLE});
    assert_status(client.action(PROPOSE, args.clone()).await, "pending");

    let mut new_authority = fixture.host.queue.authority().expect("current owner");
    new_authority.epoch = Uuid::new_v4();
    *fixture.host.queue.authority.lock().expect("authority") = Some(new_authority.clone());
    assert!(
        !fixture
            .host
            .queue
            .draft
            .lock()
            .expect("queue")
            .as_ref()
            .expect("draft")
            .owner
            .is_current(&new_authority)
    );
    assert_status(client.action(STATUS, json!({})).await, "unavailable");

    *fixture.host.queue.draft.lock().expect("queue") = None;
    assert_status(client.action(PROPOSE, args).await, "pending");
    let replacement = fixture.arm().await;
    assert_eq!(
        client.request("ping", json!({})).await.status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    assert!(
        !fixture
            .host
            .queue
            .draft
            .lock()
            .expect("queue")
            .as_ref()
            .expect("draft")
            .owner
            .is_current(&new_authority)
    );
    assert_status(replacement.action(STATUS, json!({})).await, "unavailable");
}

#[tokio::test]
async fn acp_setup_requires_direct_composer_input_only_for_submission() {
    let fixture = Fixture::new();
    let client = fixture.arm().await;
    let args = json!({"profile": EXAMPLE});
    assert_status(client.action(PROPOSE, args.clone()).await, "unavailable");
    fixture
        .wb
        .send(CALLER, "Injected prompt")
        .await
        .expect("non-composer turn");
    assert_status(client.action(PROPOSE, args.clone()).await, "unavailable");
    fixture.finish_turn().await;

    fixture.direct_turn().await;
    let queue = &fixture.host.queue;
    for composer in [None, Some("previous-composer".into())] {
        queue
            .authority
            .lock()
            .expect("authority")
            .as_mut()
            .expect("epoch")
            .composer_authority = composer;
        assert_status(client.action(PROPOSE, args.clone()).await, "unavailable");
        assert!(queue.draft.lock().expect("queue").is_none());
    }
    queue
        .authority
        .lock()
        .expect("authority")
        .as_mut()
        .expect("epoch")
        .composer_authority = Some(COMPOSER.into());
    assert!(fixture.host.mcp_setup().is_none());
    assert_status(client.action(PROPOSE, args.clone()).await, "pending");
    fixture
        .wb
        .queue(CALLER, "Queued non-composer input")
        .await
        .expect("queue next turn");
    fixture.finish_turn().await;
    assert_status(client.action(PROPOSE, args).await, "unavailable");
    assert_eq!(client.action(HELP, json!({})).await["status"], "done");

    fixture
        .host
        .queue
        .authority
        .lock()
        .expect("authority")
        .as_mut()
        .expect("epoch")
        .composer_authority = None;
    assert_status(client.action(STATUS, json!({})).await, "pending");
    fixture.host.queue.decide(Outcome::Applied);
    assert_status(client.action(STATUS, json!({})).await, "applied");
    assert_eq!(client.prompts.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn acp_setup_rechecks_the_turn_at_queue_admission() {
    let fixture = Fixture::new();
    let client = fixture.arm().await;
    fixture.direct_turn().await;
    let live = fixture.wb.live(CALLER).expect("live run");
    *fixture.host.queue.before_admission.lock().expect("callback") = Some(Box::new(move || {
        live.state().turns.front_mut().expect("composer turn").id = "another-turn".into();
    }));
    assert_status(client.action(PROPOSE, json!({"profile": EXAMPLE})).await, "unavailable");
    assert!(fixture.host.queue.draft.lock().expect("queue").is_none());
}

#[tokio::test]
async fn acp_setup_holds_the_original_grant_only_while_accepting_approval() {
    let fixture = Fixture::new();
    let client = fixture.arm().await;
    fixture.direct_turn().await;
    assert_status(client.action(PROPOSE, json!({"profile": EXAMPLE})).await, "pending");

    let owner = fixture
        .host
        .queue
        .draft
        .lock()
        .expect("queue")
        .take()
        .expect("draft")
        .owner;
    let authority = fixture.host.queue.authority().expect("current authority");
    let live = fixture.wb.live(CALLER).expect("original live run");
    let refused = owner.authorize_if_current(&authority, || {
        assert!(matches!(
            live.state.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ));
        Err::<(), _>("decision busy")
    });
    assert_eq!(refused, Some(Err("decision busy")));
    let accepted = owner.authorize_if_current(&authority, || "saving");
    assert!(
        live.state.try_lock().is_ok(),
        "the write runs after the live lock is released"
    );

    let mut stale_owner = authority.clone();
    stale_owner.epoch = Uuid::new_v4();
    assert_eq!(
        owner.authorize_if_current(&stale_owner, || panic!("stale owner accepted")),
        None::<()>
    );
    {
        let mut state = live.state();
        state.grant.as_mut().expect("grant").toolsets.app = crate::orchestra::AppActions::None;
    }
    assert!(
        owner
            .authorize_if_current(&authority, || "app actions revoked")
            .is_none()
    );
    live.state().grant = None;
    assert_eq!(
        owner.authorize_if_current(&authority, || panic!("revoked grant accepted")),
        None::<()>
    );
    assert_eq!(accepted, Some("saving"));
}

#[tokio::test]
async fn acp_setup_rechecks_sign_in_and_locality_at_admission_and_approval() {
    let fixture = Fixture::new();
    let client = fixture.arm().await;
    fixture.direct_turn().await;
    let args = json!({"profile": EXAMPLE});
    let queue = &fixture.host.queue;

    let host = fixture.host.clone();
    *queue.before_admission.lock().expect("callback") = Some(Box::new(move || {
        *host.choice_identity.lock().expect("choice identity") = "another-account".into();
    }));
    assert_status(client.action(PROPOSE, args.clone()).await, "unavailable");
    *fixture.host.choice_identity.lock().expect("choice identity") = "fixture-account".into();
    let host = fixture.host.clone();
    *queue.before_admission.lock().expect("callback") = Some(Box::new(move || {
        host.remote.store(true, Ordering::SeqCst);
    }));
    assert_status(client.action(PROPOSE, args.clone()).await, "unavailable");
    assert!(queue.draft.lock().expect("queue").is_none());

    fixture.host.remote.store(false, Ordering::SeqCst);
    let shared = fixture.host.queue.clone();
    *queue.before_admission.lock().expect("callback") = Some(Box::new(move || {
        shared
            .authority
            .lock()
            .expect("authority")
            .as_mut()
            .expect("epoch")
            .composer_authority = Some("new-composer".into());
    }));
    assert_status(client.action(PROPOSE, args.clone()).await, "unavailable");
    assert!(queue.draft.lock().expect("queue").is_none());
    queue
        .authority
        .lock()
        .expect("authority")
        .as_mut()
        .expect("epoch")
        .composer_authority = Some(COMPOSER.into());
    assert_status(client.action(PROPOSE, args).await, "pending");
    fixture.finish_turn().await;
    let owner = queue.draft.lock().expect("queue").take().expect("draft").owner;
    let authority = queue.authority().expect("unchanged epoch");
    *fixture.host.choice_identity.lock().expect("choice identity") = "another-account".into();
    assert!(owner.authorize_if_current(&authority, || "account changed").is_none());
    *fixture.host.choice_identity.lock().expect("choice identity") = "fixture-account".into();
    fixture.host.remote.store(true, Ordering::SeqCst);
    assert!(owner.authorize_if_current(&authority, || "not local").is_none());
    fixture.host.remote.store(false, Ordering::SeqCst);
    assert_eq!(owner.authorize_if_current(&authority, || "saving"), Some("saving"));
}

#[tokio::test]
async fn acp_setup_refuses_queue_contention_and_keeps_submission_retryable() {
    let fixture = Fixture::new();
    let client = fixture.arm().await;
    fixture.direct_turn().await;
    let queue = fixture.host.queue.clone();
    let (locked, ready) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    let holder = nexus_task::spawn_blocking(move || {
        let slot = queue.draft.lock().expect("queue");
        locked.send(()).expect("notify test");
        let _ = released.blocking_recv();
        drop(slot);
    });
    ready.await.expect("queue locked");
    let args = json!({"profile": EXAMPLE});
    let response = tokio::time::timeout(std::time::Duration::from_secs(5), client.action(PROPOSE, args.clone())).await;
    release.send(()).expect("release queue");
    holder.await.expect("queue holder");
    assert_status(response.expect("submission returns while queue is held"), "unavailable");
    assert_status(client.action(PROPOSE, args).await, "pending");
}

#[test]
fn acp_setup_proposal_input_is_redacted_from_tool_and_approval_events() {
    let input = json!({"id": PROPOSE, "args": {"profile": "fixture-private-value"}});
    let events = [
        WbEvent::Tool {
            id: "fixture".into(),
            parent: None,
            name: "mcp__nexus_app__do_app_action".into(),
            input: input.clone(),
        },
        WbEvent::Approval {
            request_id: "fixture-approval".into(),
            tool_use_id: None,
            tool: "nexus_app/do_app_action".into(),
            input,
            description: None,
            suggestions: vec![],
            parent: None,
        },
    ];
    let fixture = Fixture::new();
    for event in events {
        fixture.wb.append(CALLER, event).expect("store event");
    }
    let events = fixture.wb.reader().events_after(CALLER, 0).expect("session events");
    assert_eq!(events.len(), 2);
    for event in events {
        let encoded = serde_json::to_value(event).expect("serialize event");
        let text = encoded.to_string();
        assert!(text.contains(PROPOSE));
        assert!(!text.contains("fixture-private-value"));
    }
}
