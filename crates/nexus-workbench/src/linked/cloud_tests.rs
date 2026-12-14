use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use serde_json::json;

use super::*;
use crate::event::{ThreadSummary, Usage};
use crate::linked::results::{ResultStatus, Wait, WaitMode};
use crate::store::Store;
use crate::{Config, Emit, Host, Launch, LaunchRequest, ProcessEnd};

/// A Gateway that keeps each start, each message and each stop, and answers each session as `sessions` holds it.
#[derive(Default)]
struct FakeGateway {
    starts: Mutex<Vec<CloudStart>>,
    refuse: Mutex<Option<CloudRefusal>>,
    sessions: Mutex<std::collections::HashMap<String, CloudSession>>,
    /// Each session's machine history page, by thread.
    history: Mutex<std::collections::HashMap<String, Value>>,
    messages: Mutex<Vec<(String, String)>>,
    stops: Mutex<Vec<String>>,
}

impl FakeGateway {
    fn refused(&self) -> Option<CloudRefusal> {
        self.refuse.lock().expect("refuse").clone()
    }

    fn set(&self, id: &str, change: impl FnOnce(&mut CloudSession)) {
        let mut sessions = self.sessions.lock().expect("sessions");
        change(sessions.get_mut(id).expect("a session"));
    }
}

impl CloudSessions for Arc<FakeGateway> {
    fn start(&self, start: CloudStart) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        let this = self.clone();
        Box::pin(async move {
            if let Some(refusal) = this.refused() {
                return Err(refusal);
            }
            let id = format!("cs_{}", this.starts.lock().expect("starts").len() + 1);
            this.starts.lock().expect("starts").push(start);
            let session = CloudSession {
                id: id.clone(),
                ..CloudSession::default()
            };
            this.sessions.lock().expect("sessions").insert(id, session.clone());
            Ok(session)
        })
    }

    fn read(&self, id: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        let this = self.clone();
        Box::pin(async move {
            this.sessions
                .lock()
                .expect("sessions")
                .get(&id)
                .cloned()
                .ok_or(CloudRefusal {
                    status: 404,
                    code: Some("not_found".into()),
                    message: "No such session".into(),
                })
        })
    }

    fn message(&self, id: String, text: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        let this = self.clone();
        Box::pin(async move {
            if let Some(refusal) = this.refused() {
                return Err(refusal);
            }
            this.messages.lock().expect("messages").push((id.clone(), text));
            this.read(id).await
        })
    }

    fn stop(&self, id: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        let this = self.clone();
        Box::pin(async move {
            this.stops.lock().expect("stops").push(id.clone());
            this.set(&id, |session| {
                if !session.state.ended() {
                    session.state = CloudState::Stopped;
                }
            });
            this.read(id).await
        })
    }

    fn history(&self, _machine: String, thread: String) -> BoxFuture<'static, Result<Value, CloudRefusal>> {
        let this = self.clone();
        Box::pin(async move {
            Ok(this
                .history
                .lock()
                .expect("history")
                .get(&thread)
                .cloned()
                .unwrap_or_else(|| json!({"enabled": true, "events": []})))
        })
    }
}

struct TestHost {
    gateway: Option<Arc<FakeGateway>>,
}

impl Host for TestHost {
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, crate::Result<Launch>> {
        Box::pin(async { Err("no local agents in this test".into()) })
    }
    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }
    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }
    fn emit(&self, _: Emit) {}
    fn cloud_sessions(&self) -> Option<Arc<dyn CloudSessions>> {
        self.gateway
            .clone()
            .map(|gateway| Arc::new(gateway) as Arc<dyn CloudSessions>)
    }
}

struct Setup {
    workbench: Workbench,
    gateway: Arc<FakeGateway>,
    dir: std::path::PathBuf,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A workbench with one project on GitHub `acme/site` and one parent session in it, `t_parent`, whose Nexus session
/// is `sessions`' last.
fn setup(name: &str, cloud: bool, sessions: &[&str], mode: &str) -> Setup {
    let dir = std::env::temp_dir().join(format!("nexus-cloud-child-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("project folder");
    for args in [
        &["init", "--quiet"][..],
        &["remote", "add", "origin", "https://github.com/Acme/Site.git"],
    ] {
        let status = crate::process::command("git")
            .args(args)
            .current_dir(&dir)
            .status()
            .expect("git");
        assert!(status.success());
    }
    let gateway = Arc::new(FakeGateway::default());
    let host = TestHost {
        gateway: cloud.then(|| gateway.clone()),
    };
    let config = Config {
        scope: "gw|org".into(),
        ..Config::default()
    };
    let workbench = Workbench::new(Store::in_memory().expect("store"), Arc::new(host), config).expect("workbench");
    let project = workbench.add_project(&dir).expect("project");
    workbench.set_claude_trust(&project.id, true).expect("trusted");
    let summary: ThreadSummary = serde_json::from_value(json!({
        "id": "t_parent", "projectId": project.id, "title": "Lead", "agent": "claude", "model": null,
        "permissionMode": mode, "via": "nexus", "status": "idle", "costUsd": 0.0,
        "nexusSessions": sessions, "contextTokens": null, "contextWindow": null,
        "createdAt": 0, "updatedAt": 0, "archived": false, "orchestration": true,
    }))
    .expect("thread summary");
    let record = ThreadRecord {
        summary,
        native_id: "native_parent".into(),
        native_started: false,
        scope: "gw|org".into(),
        fork_from: None,
        seed: None,
        automatic_title: false,
        delivered_seq: 0,
        halt: None,
    };
    workbench.store().insert_thread(&record).expect("parent");
    Setup {
        workbench,
        gateway,
        dir,
    }
}

fn child(prompt: &str, key: Option<&str>) -> StartChild {
    StartChild {
        agent: SessionAgent::Codex,
        prompt: prompt.into(),
        title: None,
        model: Some("gpt-5".into()),
        effort: None,
        permission_mode: None,
        key: key.map(str::to_string),
        project: None,
        repo: None,
    }
}

async fn gateway_start(s: &Setup, start: StartChild) -> Result<CloudChild, OrchError> {
    match s
        .workbench
        .start_child_on("t_parent", start, ChildTransport::Gateway)
        .await?
    {
        ChildStart::Gateway(child) => Ok(child),
        ChildStart::Local(summary) => panic!("started locally: {}", summary.id),
    }
}

#[tokio::test]
async fn a_gateway_child_starts_as_a_cloud_session_under_its_parent() {
    let s = setup("start", true, &["ns_old", "ns_now"], "acceptEdits");
    let started = gateway_start(&s, child("Fix the login page.", Some("login")))
        .await
        .expect("started");
    let starts = s.gateway.starts.lock().expect("starts").clone();
    assert_eq!(starts.len(), 1);
    let start = &starts[0];
    assert_eq!(start.started_by, StartedBy::session("ns_now"));
    assert_eq!(start.repo.as_deref(), Some("acme/site"));
    assert_eq!(start.agent, "codex");
    assert_eq!(start.model.as_deref(), Some("gpt-5"));
    assert_eq!(start.prompt, "Fix the login page.");
    assert_eq!(start.title, "Fix the login page.");
    assert_eq!(start.idempotency_key, crate::linked::keyed_id("t_parent", "login"));
    assert_eq!(
        serde_json::to_value(start).expect("body"),
        json!({"repo": "acme/site", "agent": "codex", "model": "gpt-5", "prompt": "Fix the login page.",
               "title": "Fix the login page.", "idempotencyKey": start.idempotency_key,
               "startedBy": {"kind": "session", "id": "ns_now"}, "permissionMode": "acceptEdits"})
    );
    assert_eq!(started.id, "cs_1");
    assert_eq!((started.depth, started.agent), (1, SessionAgent::Codex));
    assert_eq!(
        s.workbench.cloud_children("t_parent").expect("children"),
        vec![started.clone()]
    );
    // The app's reader lists it too, to file it under its parent.
    assert_eq!(
        s.workbench.store().reader().cloud_children().expect("read"),
        vec![started.clone()]
    );
    // No local session: the child is only Gateway's.
    assert!(
        s.workbench
            .store()
            .children("t_parent")
            .expect("local children")
            .is_empty()
    );

    // A retry with the same key is the same child, and Gateway hears nothing more.
    let again = gateway_start(&s, child("Fix the login page.", Some("login")))
        .await
        .expect("retry");
    assert_eq!(again, started);
    assert_eq!(s.gateway.starts.lock().expect("starts").len(), 1);
}

#[tokio::test]
async fn the_local_transport_is_the_worktree_start() {
    let s = setup("local", true, &["ns_1"], "acceptEdits");
    let refused = s
        .workbench
        .start_child_on("t_parent", child("Build it.", None), ChildTransport::Local)
        .await
        .expect_err("no worktrees here");
    assert_eq!(refused.code, OrchCode::WorktreesUnavailable);
    assert!(s.gateway.starts.lock().expect("starts").is_empty());
}

#[tokio::test]
async fn a_gateway_refusal_keeps_its_code() {
    let s = setup("refused", true, &["ns_1"], "acceptEdits");
    *s.gateway.refuse.lock().expect("refuse") = Some(CloudRefusal {
        status: 409,
        code: Some("fan_out_limit".into()),
        message: "This session already has 8 subsessions running".into(),
    });
    let refused = gateway_start(&s, child("Build it.", None)).await.expect_err("refused");
    assert_eq!(refused.code, OrchCode::Failed);
    assert_eq!(refused.gateway_code.as_deref(), Some("fan_out_limit"));
    assert!(s.workbench.cloud_children("t_parent").expect("children").is_empty());
}

#[tokio::test]
async fn a_cloud_child_needs_cloud_sessions_and_a_parent_gateway_knows() {
    let s = setup("no-cloud", false, &["ns_1"], "acceptEdits");
    let refused = gateway_start(&s, child("Build it.", None)).await.expect_err("no cloud");
    assert_eq!((refused.code, refused.message.as_str()), (OrchCode::Failed, NO_CLOUD));

    let s = setup("no-session", true, &[], "acceptEdits");
    let refused = gateway_start(&s, child("Build it.", None))
        .await
        .expect_err("no session");
    assert_eq!(refused.message, NO_PARENT_SESSION);
    assert!(s.gateway.starts.lock().expect("starts").is_empty());
}

#[tokio::test]
async fn a_cloud_child_keeps_the_parents_checks() {
    let s = setup("plan", true, &["ns_1"], "plan");
    let refused = gateway_start(&s, child("Build it.", None)).await.expect_err("plan");
    assert_eq!(refused.code, OrchCode::PlanMode);

    let s = setup("input", true, &["ns_1"], "acceptEdits");
    for bad in [
        child("  ", None),
        child("Build it.", Some("")),
        StartChild {
            title: Some("x".repeat(MAX_TITLE + 1)),
            ..child("Build it.", None)
        },
    ] {
        let refused = gateway_start(&s, bad).await.expect_err("bad input");
        assert_eq!(refused.code, OrchCode::BadInput, "{}", refused.message);
    }
    assert!(s.gateway.starts.lock().expect("starts").is_empty());
}

/// The mode Gateway was asked to start the last cloud child in, as the body names it.
fn sent_mode(s: &Setup) -> Value {
    let starts = s.gateway.starts.lock().expect("starts");
    let start = starts.last().expect("a start");
    serde_json::to_value(start).expect("body")["permissionMode"].clone()
}

#[tokio::test]
async fn a_cloud_child_runs_at_most_in_its_parents_mode() {
    // An Ask-first parent's child asks first too, even when it asks for more.
    let s = setup("ask-first", true, &["ns_1"], "default");
    gateway_start(&s, child("Build it.", None)).await.expect("started");
    assert_eq!(sent_mode(&s), json!("default"));
    let asked = StartChild {
        permission_mode: Some(PermissionMode::BypassPermissions),
        ..child("Build more.", None)
    };
    gateway_start(&s, asked).await.expect("started");
    assert_eq!(sent_mode(&s), json!("default"));

    // A child may ask for less than its parent.
    let s = setup("lower", true, &["ns_1"], "auto");
    let asked = StartChild {
        permission_mode: Some(PermissionMode::AcceptEdits),
        ..child("Build it.", None)
    };
    gateway_start(&s, asked).await.expect("started");
    assert_eq!(sent_mode(&s), json!("acceptEdits"));

    // Gateway starts no session in Full access for another session: a Full access parent's child runs in Auto.
    let s = setup("full", true, &["ns_1"], "bypassPermissions");
    gateway_start(&s, child("Build it.", None)).await.expect("started");
    assert_eq!(sent_mode(&s), json!("auto"));
}

#[tokio::test]
async fn a_cloud_child_keeps_the_subsessions_settings() {
    // An agent turned off for subsessions.
    let s = setup("agent-off", true, &["ns_1"], "acceptEdits");
    {
        let mut config = s.workbench.inner.config.lock().expect("config");
        config.subsession_agents = config.subsession_agents.with(SessionAgent::Codex, false);
    }
    let refused = gateway_start(&s, child("Build it.", None))
        .await
        .expect_err("codex off");
    assert_eq!(refused.code, OrchCode::AgentNotAllowed);
    assert!(s.gateway.starts.lock().expect("starts").is_empty());

    // Cross-agent subsessions off: a Claude parent starts only Claude children.
    let s = setup("cross-agent-off", true, &["ns_1"], "acceptEdits");
    s.workbench.inner.config.lock().expect("config").cross_agent_off = true;
    let refused = gateway_start(&s, child("Build it.", None))
        .await
        .expect_err("cross-agent off");
    assert_eq!(refused.code, OrchCode::AgentNotAllowed);
    assert!(s.gateway.starts.lock().expect("starts").is_empty());
    let own = StartChild {
        agent: SessionAgent::Claude,
        ..child("Build it.", None)
    };
    gateway_start(&s, own).await.expect("same agent");
    assert_eq!(s.gateway.starts.lock().expect("starts").len(), 1);
}

/// A Gateway session id: `cs_` and 40 hex digits.
const ID: &str = "cs_abcabcabcabcabcabcabcabcabcabcabcabcabca";

#[tokio::test]
async fn gateway_sessions_post_the_start_and_read_a_refusal() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let (url, server) = crate::agent_launch::tests::fake_gateway(move |path, body| {
        log.lock().expect("log").push((path.to_string(), body.to_string()));
        match path {
            "/v1/sessions" if body.contains("\"full\"") => (
                409,
                json!({"error": {"code": "depth_limit", "message": "Too deep", "nexus": {"limit": 4}}}),
            ),
            "/v1/sessions" => (
                201,
                json!({"id": ID, "state": "starting", "title": "T", "error": null, "threadId": null,
                       "repo": "acme/site", "agent": "codex"}),
            ),
            "/v1/sessions/cs_abcabcabcabcabcabcabcabcabcabcabcabcabca" => {
                (200, json!({"id": ID, "state": "running", "threadId": "t_1"}))
            }
            _ => (404, json!({"error": {"code": "not_found", "message": "No"}})),
        }
    })
    .await;
    let sessions = GatewaySessions::new(nexus_client::Client::new(nexus_client::ClientOptions::new(&url)));
    let start = CloudStart {
        repo: Some("acme/site".into()),
        agent: "codex".into(),
        model: None,
        prompt: "Build it.".into(),
        title: "T".into(),
        idempotency_key: "k1".into(),
        started_by: StartedBy::session("ns_1"),
        permission_mode: PermissionMode::Default,
    };
    let session = sessions.start(start.clone()).await.expect("started");
    assert_eq!((session.id.as_str(), session.state), (ID, CloudState::Starting));
    let (path, body) = seen.lock().expect("log")[0].clone();
    assert_eq!(path, "/v1/sessions");
    assert_eq!(
        serde_json::from_str::<Value>(&body).expect("json"),
        serde_json::to_value(&start).expect("start")
    );
    let read = sessions.read(ID.into()).await.expect("read");
    assert_eq!(
        (read.state, read.thread_id.as_deref()),
        (CloudState::Running, Some("t_1"))
    );

    let refused = sessions
        .start(CloudStart {
            idempotency_key: "full".into(),
            ..start
        })
        .await
        .expect_err("refused");
    assert_eq!(refused.status, 409);
    assert_eq!(refused.code.as_deref(), Some("depth_limit"));
    let error = refusal_error(refused);
    assert_eq!(error.gateway_code.as_deref(), Some("depth_limit"));
    assert_eq!(
        error.message,
        "This session can't start more nested subsessions. Continue the work here."
    );
    server.abort();
}

fn turn_end(seq: i64, text: &str) -> Vec<Value> {
    vec![
        json!({"seq": seq - 2, "at": 0, "body": json!({"kind": "turnStart", "turnId": format!("t{seq}")}).to_string()}),
        json!({"seq": seq - 1, "at": 0, "body": json!({"kind": "text", "id": "x", "text": text, "parent": null}).to_string()}),
        json!({"seq": seq, "at": 0, "body": json!({"kind": "turnEnd", "turnId": format!("t{seq}"), "status": "completed",
            "costUsd": null, "durationMs": 1, "error": null}).to_string()}),
    ]
}

/// A cloud child whose agent started on `t_cloud`, on machine `cm_1`.
async fn running_child(s: &Setup) -> CloudChild {
    let child = gateway_start(s, child("Build it.", Some("build")))
        .await
        .expect("started");
    s.gateway.set(&child.id, |session| {
        session.state = CloudState::Running;
        session.thread_id = Some("t_cloud".into());
        session.machine = Some(json!({ "id": "cm_1" }));
    });
    child
}

fn tool_text(answer: &Value) -> Value {
    serde_json::from_str(answer["content"][0]["text"].as_str().unwrap_or_default()).unwrap_or(Value::Null)
}

async fn tool(s: &Setup, name: &str, args: Value) -> Value {
    match crate::orchestra::tools::call(&s.workbench, "t_parent", name, Some(&args)).await {
        Some(crate::orchestra::tools::Call::Now(answer)) => answer,
        _ => panic!("{name} did not answer now"),
    }
}

#[tokio::test]
async fn message_list_wait_and_stop_reach_a_cloud_child() {
    let s = setup("ops", true, &["ns_1"], "acceptEdits");
    let child = running_child(&s).await;

    // list_sessions: the cloud child is listed, at work, with no result yet.
    let listed = tool_text(&tool(&s, "list_sessions", json!({})).await);
    let row = &listed["sessions"][0];
    assert_eq!(
        (
            row["session_id"].as_str(),
            row["status"].as_str(),
            row["location"].as_str()
        ),
        (Some("cs_1"), Some("running"), Some("cloud"))
    );
    assert_eq!(row["has_result"], false);

    // wait_sessions with no turn yet: it times out with the child still running.
    let wait = Wait {
        session_ids: Some(vec![child.id.clone()]),
        timeout: Duration::from_secs(1),
        mode: WaitMode::All,
    };
    let answer = s
        .workbench
        .wait_with_cloud("t_parent", wait.clone())
        .await
        .expect("wait");
    assert!(answer.timed_out && answer.results.is_empty(), "{answer:?}");
    assert_eq!(answer.running[0].session_id, "cs_1");

    // Its turn ends: the wait answers with its last text, once.
    s.gateway.history.lock().expect("history").insert(
        "t_cloud".into(),
        json!({"enabled": true, "events": turn_end(3, "Built. Tests: 2 passed")}),
    );
    let listed = tool_text(&tool(&s, "list_sessions", json!({})).await);
    assert_eq!(
        (
            listed["sessions"][0]["status"].as_str(),
            listed["sessions"][0]["has_result"].as_bool()
        ),
        (Some("idle"), Some(true))
    );
    let answer = s
        .workbench
        .wait_with_cloud("t_parent", wait.clone())
        .await
        .expect("wait");
    assert!(!answer.timed_out, "{answer:?}");
    assert_eq!(answer.results.len(), 1);
    let result = &answer.results[0];
    assert_eq!(
        (
            result.session_id.as_str(),
            result.status,
            result.last_message.as_str(),
            result.seq
        ),
        ("cs_1", ResultStatus::Completed, "Built. Tests: 2 passed", 3)
    );
    assert!(answer.text().contains("<nexus-session-result session=\"cs_1\""));
    let again = s
        .workbench
        .wait_with_cloud("t_parent", wait.clone())
        .await
        .expect("wait");
    assert!(
        again.results.is_empty() && again.running.is_empty() && !again.timed_out,
        "{again:?}"
    );

    // message_session: Gateway queues it, with the parent named.
    let sent = tool(
        &s,
        "message_session",
        json!({"session_id": "cs_1", "text": "Now add a test."}),
    )
    .await;
    assert_eq!(sent["isError"], false, "{sent}");
    assert_eq!(tool_text(&sent)["status"], "queued");
    let messages = s.gateway.messages.lock().expect("messages").clone();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].0, "cs_1");
    assert!(
        messages[0]
            .1
            .starts_with("Message from the session that started you, \"Lead\".")
    );
    assert!(messages[0].1.ends_with("Now add a test."));

    // stop_session: Gateway stops it; the wait then reports its end once.
    let stopped = tool(&s, "stop_session", json!({"session_id": "cs_1"})).await;
    assert_eq!(
        tool_text(&stopped),
        json!({"session_id": "cs_1", "status": "stopped", "was_running": true})
    );
    assert_eq!(s.gateway.stops.lock().expect("stops").clone(), ["cs_1"]);
    let ended = s
        .workbench
        .wait_with_cloud("t_parent", wait.clone())
        .await
        .expect("wait");
    assert_eq!(ended.results.len(), 1, "{ended:?}");
    assert_eq!(ended.results[0].status, ResultStatus::Stopped);
    let quiet = s.workbench.wait_with_cloud("t_parent", wait).await.expect("wait");
    assert!(quiet.results.is_empty() && quiet.running.is_empty(), "{quiet:?}");
    let listed = tool_text(&tool(&s, "list_sessions", json!({})).await);
    assert_eq!(listed["sessions"][0]["status"], "interrupted");
}

#[tokio::test]
async fn a_gateway_refusal_is_a_tool_result_with_its_code() {
    let s = setup("tool-refusal", true, &["ns_1"], "acceptEdits");
    running_child(&s).await;
    *s.gateway.refuse.lock().expect("refuse") = Some(CloudRefusal {
        status: 409,
        code: Some("session_ended".into()),
        message: "The session stopped".into(),
    });
    let refused = tool(&s, "message_session", json!({"session_id": "cs_1", "text": "More."})).await;
    assert_eq!(refused["isError"], true);
    assert_eq!(
        tool_text(&refused),
        json!({"code": "session_ended", "message": "The session stopped"})
    );
    // A local refusal keeps the workbench's code.
    let local = crate::orchestra::tools::result(Err(OrchError::new(OrchCode::Busy, "busy")));
    assert_eq!(tool_text(&local)["code"], "busy");
}

#[tokio::test]
async fn a_cloud_wait_names_only_its_own_children() {
    let s = setup("not-yours", true, &["ns_1"], "acceptEdits");
    running_child(&s).await;
    let wait = Wait {
        session_ids: Some(vec!["cs_1".into(), "cs_other".into()]),
        timeout: Duration::from_secs(1),
        mode: WaitMode::Any,
    };
    // cs_other is no cloud child: the local wait refuses it.
    let refused = s
        .workbench
        .wait_with_cloud("t_parent", wait)
        .await
        .expect_err("not yours");
    assert_eq!(refused.code, OrchCode::NotYourSession);
    let refused = s
        .workbench
        .message_cloud_child("t_parent", "cs_other", "Hi")
        .await
        .expect_err("not yours");
    assert_eq!(refused.code, OrchCode::NotYourSession);
}

fn placed(location: placement::Location, device: Option<&str>) -> placement::Placement {
    placement::Placement {
        location,
        device: device.map(str::to_string),
    }
}

#[tokio::test]
async fn auto_follows_the_projects_runs_on_and_cloud_starts_a_gateway_child() {
    use crate::project_defaults::{ProjectDefaults, RunsOn};
    use placement::Location;
    let s = setup("placement", true, &["ns_1"], "acceptEdits");
    let project = s.workbench.record("t_parent").expect("parent").summary.project_id;
    let place = |location, device| s.workbench.place_child("t_parent", &placed(location, device));

    assert_eq!(place(Location::Auto, None).expect("auto"), ChildTransport::Local);
    assert_eq!(place(Location::Cloud, None).expect("cloud"), ChildTransport::Gateway);
    s.workbench
        .set_project_defaults(
            &project,
            ProjectDefaults {
                runs_on: Some(RunsOn::Cloud),
                ..Default::default()
            },
        )
        .expect("defaults");
    let auto = place(Location::Auto, None).expect("auto");
    assert_eq!(auto, ChildTransport::Gateway);
    assert_eq!(place(Location::Local, None).expect("local"), ChildTransport::Local);

    // `auto` on a Runs on Cloud project starts a Gateway child.
    let started = s
        .workbench
        .start_child_on("t_parent", child("Build it.", None), auto)
        .await
        .expect("started");
    assert!(matches!(started, ChildStart::Gateway(_)), "{started:?}");
    assert_eq!(s.gateway.starts.lock().expect("starts").len(), 1);

    // A device: only this computer, and never with a cloud location.
    let (_, name) = s.workbench.store().computer_identity().expect("identity");
    let upper = name.to_uppercase();
    assert_eq!(
        place(Location::Local, Some(&upper)).expect("this computer"),
        ChildTransport::Local
    );
    let other = place(Location::Local, Some("someone-elses-laptop")).expect_err("other device");
    assert_eq!(other.gateway_code.as_deref(), Some("device_unavailable"));
    assert_eq!(
        place(Location::Cloud, Some(&name)).expect_err("device in cloud").code,
        OrchCode::BadInput
    );
}

#[test]
fn start_session_takes_location_and_device_and_says_when_to_pick_each() {
    let tools = crate::orchestra::tools::list(crate::linked::SubsessionAgents::all());
    let start = tools
        .iter()
        .find(|tool| tool["name"] == "start_session")
        .expect("start_session");
    let props = &start["inputSchema"]["properties"];
    assert_eq!(props["location"]["enum"], json!(["auto", "cloud", "local"]));
    assert_eq!(props["location"]["default"], "auto");
    let words = props["location"]["description"].as_str().expect("words");
    for phrase in [
        "auto: the project's Runs on default",
        "cloud: a cloud machine of its own",
        "while this computer sleeps",
        "local: a worktree on this computer",
        "uncommitted files",
    ] {
        assert!(words.contains(phrase), "{phrase}: {words}");
    }
    assert!(
        props["device"]["description"]
            .as_str()
            .expect("device")
            .contains("by its name or id")
    );
    assert_eq!(start["inputSchema"]["required"], json!(["agent", "prompt"]));
}
