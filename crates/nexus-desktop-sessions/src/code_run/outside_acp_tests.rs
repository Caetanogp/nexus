use std::{path::PathBuf, sync::Arc};

use nexus_desktop_mcp::outside::{Outside, grants::Scope, tools};
use nexus_workbench::{
    event::ThreadSummary,
    local_acp::LOCAL_ONLY,
    store::{Store, ThreadRecord},
};
use serde_json::{Value, json};

use super::{SessionFixture, wait_until};
use crate::outside::GpuiOutside;

struct Client {
    outside: Outside,
    host: GpuiOutside,
    token: String,
}

impl Client {
    fn new(host: GpuiOutside, scope: Scope) -> Arc<Self> {
        let outside = Outside::new(Default::default());
        let token = outside.grants().add("fixture", scope).expect("grant outside access");
        Arc::new(Self { outside, host, token })
    }

    async fn request(self: &Arc<Self>, method: &str, params: Value) -> Value {
        let client = self.clone();
        let request = json!({
            "token": self.token,
            "message": {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
        });
        nexus_task::spawn_blocking(move || client.outside.handle(&client.host, &request))
            .await
            .expect("run outside MCP request")["result"]
            .clone()
    }

    async fn call(self: &Arc<Self>, name: &str, args: Value) -> Result<Value, String> {
        let result = self
            .request("tools/call", json!({"name": name, "arguments": args}))
            .await;
        if result["isError"] == false {
            Ok(result["structuredContent"].clone())
        } else {
            Err(result["content"][0]["text"].as_str().expect("tool error").into())
        }
    }

    async fn show_until(self: &Arc<Self>, id: &Value, ready: impl Fn(&Value) -> bool) -> Value {
        let ready = &ready;
        wait_until(|| async {
            let shown = self
                .call(tools::SHOW, json!({"session_id": id}))
                .await
                .expect("show session");
            ready(&shown).then_some(shown)
        })
        .await
    }
}

fn insert_builtin(fixture: &SessionFixture, id: &str, name: Option<&str>, updated_at: i64) {
    let summary: ThreadSummary = serde_json::from_value(json!({
        "id": id, "projectId": fixture.project, "name": name, "title": id,
        "agent": "claude", "permissionMode": "default", "via": "nexus",
        "status": "idle", "costUsd": 0, "createdAt": 1, "updatedAt": updated_at, "archived": false,
        "nexusSessions": [],
    }))
    .expect("built-in summary");
    Store::open(&fixture.bound.dir.path().join(nexus_workbench::reader::STORE_FILE))
        .unwrap()
        .insert_thread(&ThreadRecord {
            summary,
            native_id: id.into(),
            native_started: false,
            scope: fixture.bound.host.scope(),
            fork_from: None,
            seed: None,
            automatic_title: false,
            delivered_seq: 0,
            halt: None,
        })
        .expect("insert the built-in session");
}

#[tokio::test]
async fn outside_lookup_keeps_a_builtin_name_shaped_like_a_custom_id() {
    let fixture = SessionFixture::new().await;
    let name = uuid::Uuid::now_v7().to_string();
    insert_builtin(&fixture, "t_builtin", Some(&name), 1);
    let client = Client::new(fixture.outside(false, false), Scope::Act);
    let shown = client.call(tools::SHOW, json!({"session_id": name})).await.unwrap();
    assert_eq!(shown["id"], "t_builtin");
    let renamed = client
        .call(tools::NAME, json!({"session_id": name, "name": "renamed"}))
        .await
        .unwrap();
    assert_eq!(renamed["id"], "t_builtin");
    assert_eq!(renamed["name"], "renamed");
}

#[tokio::test]
async fn outside_list_preserves_a_full_builtin_page() {
    let fixture = SessionFixture::new().await;
    insert_builtin(&fixture, "t_older", None, 1);
    insert_builtin(&fixture, "t_newer", None, 2);
    let profile = fixture.approve("fresh", false).await;
    let id = fixture.start(profile, "session-id").await;
    let client = Client::new(fixture.outside(true, false), Scope::Read);
    let listed = client
        .call(tools::LIST, json!({"project": fixture.project, "limit": 1}))
        .await
        .unwrap();
    let rows = listed["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["id"], "t_newer");
    assert_eq!(rows[1]["id"], id);
    assert_eq!(rows[1]["profileName"], "fresh");
    fixture.runner.wb.drain_local_acp().await;
}

#[tokio::test]
async fn outside_tools_drive_an_approved_local_acp_peer() {
    let fixture = SessionFixture::new().await;
    let profile = fixture.approve("fresh", false).await.to_string();
    let blocked = fixture.approve("fresh", true).await.to_string();
    let client = Client::new(fixture.outside(true, false), Scope::Act);
    let catalog = client.request("tools/list", json!({})).await;
    assert!(
        catalog["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == tools::ANSWER_APPROVAL)
    );
    let found = client
        .call(tools::FIND, json!({"query": "acp.profiles.list"}))
        .await
        .unwrap();
    assert!(
        found["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|action| action["id"] == "acp.profiles.list")
    );
    let listed = client
        .call(tools::DO, json!({"id": "acp.profiles.list"}))
        .await
        .unwrap();
    let entries = listed["result"]["profiles"].as_array().expect("approved profiles");
    assert!(
        entries
            .iter()
            .any(|entry| entry["id"] == profile && entry["launchable"] == true)
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry["id"] == blocked && entry["launchable"] == false && entry["reason"].is_string())
    );

    let start = json!({"profile_id": profile, "project": fixture.project, "prompt": "process-id"});
    for (key, value) in [
        ("worktree", json!(false)),
        ("model", json!("test")),
        ("permission_mode", json!("default")),
        ("name", json!("test")),
    ] {
        let mut args = start.clone();
        args[key] = value;
        let error = client
            .call(tools::START, args)
            .await
            .expect_err("refuse unsupported start option");
        assert!(error.contains(key), "{error}");
    }
    let started = client.call(tools::START, start).await.expect("start approved peer");
    let id = &started["id"];
    let shown = client
        .show_until(id, |shown| shown["turns"][0]["status"] == "completed")
        .await;
    let pid: u32 = shown["turns"][0]["answer"].as_str().unwrap().parse().expect("peer PID");
    let process = PathBuf::from(format!("/proc/{pid}"));
    assert!(process.exists(), "peer should still be running");
    let listed = client.call(tools::LIST, json!({})).await.unwrap();
    assert!(
        listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == *id && row["agent"] == "acp")
    );

    let as_session = json!({"session_id": id, "token": "fixture"});
    let error = client
        .call(tools::LIST, json!({"as_session": as_session}))
        .await
        .expect_err("no custom token");
    assert!(error.contains("cannot use as_session"), "{error}");
    let error = client
        .call(
            tools::SEND,
            json!({"session_id": id, "text": "ask",
        "as_session": {"session_id": "built-in", "token": "fixture"}}),
        )
        .await
        .expect_err("no custom inbox");
    assert!(error.contains("cannot use as_session"), "{error}");

    client
        .call(tools::SEND, json!({"session_id": id, "text": "ask"}))
        .await
        .unwrap();
    let shown = client
        .show_until(id, |shown| shown["pendingApprovals"][0]["requestId"].is_string())
        .await;
    assert_eq!(shown["turns"][1]["answer"], "First second");
    assert_eq!(shown["toolCalls"][0]["id"], "read-2");
    let answer =
        json!({"session_id": id, "request_id": shown["pendingApprovals"][0]["requestId"], "decision": "allow"});
    let reader = Client::new(fixture.outside(true, false), Scope::Read);
    assert!(
        reader
            .call(tools::ANSWER_APPROVAL, answer.clone())
            .await
            .unwrap_err()
            .contains("may only read")
    );
    for (key, value) in [
        ("message", json!("extra")),
        ("suggestion", json!(0)),
        ("answers", json!({})),
    ] {
        let mut args = answer.clone();
        args[key] = value;
        assert!(
            client
                .call(tools::ANSWER_APPROVAL, args)
                .await
                .unwrap_err()
                .contains(key)
        );
    }
    client.call(tools::ANSWER_APPROVAL, answer).await.unwrap();
    client
        .show_until(id, |shown| shown["turns"][1]["status"] == "completed")
        .await;

    client
        .call(tools::SEND, json!({"session_id": id, "text": "ask"}))
        .await
        .unwrap();
    client
        .show_until(id, |shown| shown["pendingApprovals"][0]["requestId"].is_string())
        .await;
    client.call(tools::STOP, json!({"session_id": id})).await.unwrap();
    client
        .show_until(id, |shown| shown["turns"][2]["status"] == "interrupted")
        .await;
    assert!(process.exists(), "a cooperative interrupt must leave the peer running");

    client
        .call(tools::SEND, json!({"session_id": id, "text": "ignore-cancel"}))
        .await
        .unwrap();
    client
        .show_until(id, |shown| shown["turns"][2]["prompt"] == "ignore-cancel")
        .await;
    client.call(tools::STOP, json!({"session_id": id})).await.unwrap();
    wait_until(|| async { (!process.exists()).then_some(()) }).await;
    fixture.runner.wb.drain_local_acp().await;
}

#[tokio::test]
async fn outside_tools_refuse_custom_sessions_without_a_local_runner() {
    const CHILD: &str = "NEXUS_TEST_ACP_OUTSIDE_SWITCH_OFF";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                concat!(
                    module_path!(),
                    "::outside_tools_refuse_custom_sessions_without_a_local_runner"
                )
                .split_once("::")
                .expect("crate module")
                .1,
            ])
            .env(CHILD, "1")
            .env_remove("NEXUS_DESKTOP_LOCAL_ACP")
            .output()
            .expect("run with the production switch unset");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    let fixture = SessionFixture::new().await;
    let profile = fixture.approve("fresh", false).await;
    let id = fixture.start(profile, "session-id").await;
    let opted_in = crate::code_run::acp_proposals::Adapter::enabled(
        fixture.bound.dir.path(),
        true,
        fixture.bound.host.mcp_setup.clone(),
    )
    .is_some();
    for (enabled, keep_running) in [(opted_in, false), (true, true)] {
        let client = Client::new(fixture.outside(enabled, keep_running), Scope::Act);
        let catalog = client.request("tools/list", json!({})).await;
        let tools = catalog["tools"].as_array().unwrap();
        assert!(!tools.iter().any(|tool| tool["name"] == tools::ANSWER_APPROVAL));
        let start = tools.iter().find(|tool| tool["name"] == tools::START).unwrap();
        assert!(start["inputSchema"]["properties"].get("profile_id").is_none());
        assert_eq!(
            client
                .call(
                    tools::START,
                    json!({
                        "profile_id": profile.to_string(), "project": fixture.project, "prompt": "session-id"
                    })
                )
                .await
                .unwrap_err(),
            LOCAL_ONLY
        );
        let found = client
            .call(tools::FIND, json!({"query": "acp.profiles.list"}))
            .await
            .unwrap();
        assert!(
            !found["actions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|action| action["id"] == "acp.profiles.list")
        );
        let listed = client.call(tools::LIST, json!({})).await.unwrap();
        assert!(!listed["sessions"].as_array().unwrap().iter().any(|row| row["id"] == id));
        for (tool, args) in [
            (tools::SHOW, json!({"session_id": id})),
            (tools::SEND, json!({"session_id": id, "text": "ask"})),
            (tools::STOP, json!({"session_id": id})),
            (
                tools::ANSWER_APPROVAL,
                json!({"session_id": id, "request_id": "unknown", "decision": "deny"}),
            ),
            (tools::DO, json!({"id": "acp.profiles.list"})),
        ] {
            assert_eq!(client.call(tool, args).await.unwrap_err(), LOCAL_ONLY);
        }
    }
    fixture.runner.wb.drain_local_acp().await;
}
