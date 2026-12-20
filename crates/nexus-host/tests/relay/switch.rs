//! The Desktop relay reaches the host's switch command. The two stand-ins record their actual prompts.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use nexus_remote::machine::{Backoff, Remote, Status};
use nexus_remote::relay::RelayLink;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::{MACHINE, PERSON_TOKEN, State, Statuses, fake_gateway, fast, sources, until};
use crate::common::start_switch;

const CODEX: &str = "gpt-5.3-codex";
const OPUS: &str = "claude-opus-5-5";

async fn call(remote: &Remote, name: &str, args: Value) -> Value {
    remote
        .call(name, args)
        .await
        .unwrap_or_else(|error| panic!("{name}: {error}"))
}

struct Session<'a> {
    remote: &'a Remote,
    id: &'a str,
    project: &'a Value,
}

impl Session<'_> {
    async fn check(&self, agent: &str, model: &str, via: &str) -> Value {
        let threads = call(self.remote, "wb_threads", json!({})).await;
        let session = threads
            .as_array()
            .expect("threads")
            .iter()
            .find(|s| s["id"] == self.id)
            .expect("same thread");
        assert_eq!(session["projectId"], self.project["id"]);
        assert_eq!(session["agent"], agent);
        assert_eq!(session["model"], model);
        assert_eq!(session["via"], via);
        assert_eq!(session["permissionMode"], "acceptEdits");
        session.clone()
    }

    async fn connection(&self) -> Value {
        call(self.remote, "wb_connection", json!({"threadId": self.id})).await
    }

    async fn events(&self) -> Vec<Value> {
        call(
            self.remote,
            "wb_thread_events",
            json!({"threadId": self.id, "afterSeq": 0}),
        )
        .await
        .as_array()
        .expect("events")
        .iter()
        .map(|e| e["event"].clone())
        .collect()
    }

    async fn wait_for(&self, kind: &str, count: usize) -> Vec<Value> {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let events = self.events().await;
                if events.iter().filter(|event| event["kind"] == kind).count() >= count {
                    return events;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("waiting for {kind} #{count}"))
    }

    async fn send(&self, text: &str) {
        call(
            self.remote,
            "wb_send",
            json!({"threadId": self.id, "text": text, "images": []}),
        )
        .await;
    }

    async fn switch(&self, from: &str, to: &str, model: &str, via: &str) -> Result<Value, String> {
        self.remote
            .call(
                "wb_thread_switch_agent",
                json!({
                    "threadId": self.id, "expectedAgent": from, "agent": to,
                    "model": model, "effort": null, "via": via, "account": null, "fast": false,
                }),
            )
            .await
            .map_err(String::from)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switching_codex_and_claude_code_opus_keeps_files_history_and_the_live_turn() {
    let running = start_switch("relay-switch");
    let state = Arc::new(Mutex::new(State::default()));
    let port = fake_gateway(state.clone()).await;
    let gateway = format!("http://127.0.0.1:{port}");
    std::fs::write(
        running.root.join("cloud.json"),
        json!({"machineId": MACHINE}).to_string(),
    )
    .expect("cloud marker");
    let env = running.root.join("agent.env");
    std::fs::write(running.repo.join("draft.txt"), "uncommitted work").expect("draft");
    let input = |agent| {
        std::fs::read_to_string(running.root.join("memory").join(format!("{agent}-input.txt"))).expect("CLI input")
    };

    let (stop, stopped) = watch::channel(false);
    let line_out = nexus_task::spawn(nexus_host::relay::run_with(
        running.server.clone(),
        sources(&running.root, port),
        stopped,
        fast(),
    ));
    until("control connection", || state.lock().is_ok_and(|s| s.control.is_some())).await;
    let link = RelayLink::new(&gateway, MACHINE, PERSON_TOKEN).expect("relay");
    let statuses = Arc::new(Statuses(Mutex::new(Vec::new())));
    let backoff = Backoff {
        first: Duration::from_millis(50),
        max: Duration::from_millis(200),
        healthy: Duration::from_secs(60),
    };
    let remote = Remote::start(Arc::new(link), statuses.clone(), backoff);
    until("connected", || matches!(remote.status(), Status::Connected { .. })).await;

    let project = call(&remote, "wb_project_add", json!({"path": running.repo})).await;
    let created = call(
        &remote,
        "wb_thread_create",
        json!({
            "projectId": project["id"], "agent": "codex", "model": CODEX,
            "permissionMode": "acceptEdits", "effort": null, "via": "nexus",
            "text": "Remember TASK_ALPHA", "images": [], "worktree": null,
        }),
    )
    .await;
    let s = Session {
        remote: &remote,
        id: created["id"].as_str().expect("thread"),
        project: &project,
    };
    s.wait_for("turnEnd", 1).await;
    s.check("codex", CODEX, "nexus").await;
    assert_eq!(s.connection().await["model"], CODEX);
    assert!(input("codex").contains("Remember TASK_ALPHA"));

    let original = s.connection().await;
    let refusal = s
        .switch("codex", "claude", OPUS, "subscription")
        .await
        .expect_err("missing plan");
    assert!(refusal.contains("plan sign-in"), "{refusal}");
    assert_eq!(s.connection().await["generation"], original["generation"]);
    nexus_client::config::write_private(&env, b"CLAUDE_CODE_OAUTH_TOKEN=fixture-plan\n").expect("plan");
    let switched = s
        .switch("codex", "claude", OPUS, "subscription")
        .await
        .expect("switch to Claude");
    assert_eq!(switched["id"], s.id);
    s.check("claude", OPUS, "subscription").await;
    s.send("Continue with Claude").await;
    s.wait_for("turnEnd", 2).await;
    let claude = s.connection().await;
    assert_eq!(claude["model"], OPUS);
    assert_eq!(claude["via"], "subscription");
    let prompt = input("claude");
    assert!(
        prompt.contains("TASK_ALPHA") && prompt.contains("Continue with Claude"),
        "{prompt}"
    );

    let before_disconnect = s.events().await;
    remote.drop_connection();
    until("reconnected", || {
        statuses.0.lock().is_ok_and(|statuses| {
            statuses
                .iter()
                .filter(|status| matches!(status, Status::Connected { .. }))
                .count()
                >= 2
        })
    })
    .await;
    s.check("claude", OPUS, "subscription").await;
    assert_eq!(s.connection().await["generation"], claude["generation"]);

    assert!(s.events().await.starts_with(&before_disconnect));
    // A retry after reconnect needs no new launch, even when the plan sign-in is no longer present.
    std::fs::remove_file(&env).expect("remove sign-in");
    let retried = s
        .switch("codex", "claude", OPUS, "subscription")
        .await
        .expect("retry completed choice");
    assert_eq!(retried["id"], s.id);

    // The unsupported destination must not interrupt this turn or write another switch boundary.
    s.send("slow").await;
    s.wait_for("turnStart", 3).await;
    let refusal = s
        .switch("claude", "codex", CODEX, "subscription")
        .await
        .expect_err("cloud Codex on the plan needs the machine's own sign-in first");
    assert!(
        refusal.contains("Codex") && refusal.contains("not signed in") && refusal.contains("Team API"),
        "{refusal}"
    );
    assert_eq!(s.check("claude", OPUS, "subscription").await["status"], "running");
    assert_eq!(s.connection().await["generation"], claude["generation"]);
    call(&remote, "wb_interrupt", json!({"threadId": s.id})).await;
    s.wait_for("turnEnd", 3).await;

    let switched = s
        .switch("claude", "codex", CODEX, "nexus")
        .await
        .expect("return to Codex");
    assert_eq!(switched["id"], s.id);
    s.send("Continue with Codex").await;
    let history = s.wait_for("turnEnd", 4).await;
    s.check("codex", CODEX, "nexus").await;
    let codex = s.connection().await;
    assert_eq!(codex["model"], CODEX);
    assert_eq!(codex["via"], "nexus");
    let prompt = input("codex");
    assert!(
        prompt.contains("Continue with Claude") && prompt.contains("Continue with Codex"),
        "{prompt}"
    );
    let fields = |kind, key: &str| {
        history
            .iter()
            .filter(|e| e["kind"] == kind)
            .map(|e| e[key].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(fields("agentSwitched", "to"), ["claude", "codex"]);
    assert_eq!(
        fields("user", "text"),
        [
            "Remember TASK_ALPHA",
            "Continue with Claude",
            "slow",
            "Continue with Codex"
        ]
    );
    let read = call(&remote, "wb_file_read", json!({"threadId": s.id, "path": "draft.txt"})).await;
    assert_eq!(read["text"], "uncommitted work");
    let unsupported = s
        .switch("codex", "antigravity", "other", "subscription")
        .await
        .expect_err("unsupported switch");
    assert!(unsupported.contains("Choose Claude Code or Codex"), "{unsupported}");
    // A separate account uses its own profile, not the host's default sign-in.
    let account = running
        .api
        .workbench()
        .add_account(nexus_workbench::event::SessionAgent::Claude, &running.root.join("home"))
        .expect("profile");
    let profile = call(
        &remote,
        "wb_thread_switch_agent",
        json!({
            "threadId": s.id, "expectedAgent": "codex", "agent": "claude", "model": OPUS,
            "via": "subscription", "account": account,
        }),
    )
    .await;
    assert_eq!(profile["account"], account);
    call(&remote, "wb_stop", json!({"threadId": s.id})).await;
    remote.close();
    let _ = stop.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(5), line_out).await;
    let _ = running.stop.send(true);
    running.api.workbench().shutdown().await;
    let _ = std::fs::remove_dir_all(&running.root);
}
