use super::*;
use nexus_agent_memory::{Sharing, tools as memory};

mod actions;
mod binding;
mod policy;
mod rename;
mod safety;

fn fixture(http: bool) -> Fixture {
    let mut fixture = Fixture::new();
    if http {
        fixture.values.insert("ACP_HTTP".into(), "1".into());
    }
    fixture
}

fn memory_workbench(fixture: &Fixture) -> Workbench {
    let memory = nexus_agent_memory::Store::new(fixture.dir.path().join("memory"));
    memory.set_enabled(true).expect("enable the synthetic local store");
    Workbench::new(
        Store::open(&fixture.store_path()).expect("open fixture history"),
        fixture.host.clone(),
        Config {
            scope: SCOPE.into(),
            memory: Some(memory),
            ..Config::default()
        },
    )
    .expect("start fixture workbench")
}

fn desktop(fixture: &Fixture) -> (Workbench, String) {
    let wb = memory_workbench(fixture);
    let project = wb
        .store()
        .add_project(fixture.dir.path(), 1)
        .expect("register the synthetic project");
    (wb, project.id)
}

fn request(enabled: bool, groups: &[&str]) -> Option<Value> {
    Some(json!({"enabled": enabled, "groups": groups}))
}

fn launch(fixture: &Fixture, wb: &Workbench, project: &str) -> LocalProcess {
    fixture.fresh_for_project(wb, project).expect("launch the fixture peer")
}

fn queue(process: &LocalProcess, command: &Value) {
    process
        .prompt(format!("mcp:{command}"))
        .expect("queue a loopback tool request");
}

async fn call(fixture: &Fixture, process: &mut LocalProcess, command: Value) -> Value {
    queue(process, &command);
    turn(process, TurnStatus::Completed).await;
    fixture
        .trace()
        .into_iter()
        .rev()
        .find_map(|record| record.get("mcp_call").cloned())
        .expect("peer records the local answer")
}

fn tool(name: &str, arguments: Value) -> Value {
    json!({"method": "tools/call", "params": {"name": name, "arguments": arguments}})
}

fn memory_result(answer: &Value) -> Value {
    assert_eq!(answer["status"], 200);
    assert_eq!(answer["body"]["result"]["isError"], false);
    serde_json::from_str(
        answer["body"]["result"]["content"][0]["text"]
            .as_str()
            .expect("memory result text"),
    )
    .expect("memory result JSON")
}

fn endpoint(fixture: &Fixture) -> String {
    fixture
        .trace()
        .into_iter()
        .rev()
        .find_map(|record| record["mcp"][0].as_str().map(str::to_owned))
        .expect("endpoint sent to peer")
}

#[tokio::test]
async fn authenticated_memory_is_scoped_and_resumes_with_a_fresh_endpoint() {
    let fixture = fixture(true);
    fixture.approve_profile(true, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let mut process = launch(&fixture, &wb, &project);
    ready(&mut process).await;

    let env = fixture.trace()[0]["env"].clone();
    for name in [
        crate::mcp_servers::URL_VAR,
        crate::mcp_servers::TOKEN_VAR,
        crate::orchestra::TOKEN_VAR,
    ] {
        assert_eq!(env[name], false, "the grant does not use {name}");
    }
    let denied = call(
        &fixture,
        &mut process,
        json!({"method": "tools/list", "wrongBearer": true}),
    )
    .await;
    assert_eq!(denied["status"], 401);

    let opened = call(&fixture, &mut process, json!({"method": "initialize"})).await;
    let instructions = opened["body"]["result"]["instructions"]
        .as_str()
        .expect("memory instructions");
    assert!(instructions.contains("approved memory tools"));
    assert!(!instructions.contains("start_session") && !instructions.contains("terminal_run"));

    let listed = call(&fixture, &mut process, json!({"method": "tools/list"})).await;
    let names = listed["body"]["result"]["tools"]
        .as_array()
        .expect("tool list")
        .iter()
        .map(|definition| definition["name"].as_str().expect("tool name"))
        .collect::<Vec<_>>();
    assert_eq!(names, memory::NAMES);

    let saved = memory_result(
        &call(
            &fixture,
            &mut process,
            tool("remember", json!({"text": "offline memory"})),
        )
        .await,
    );
    let id = saved["id"].as_str().expect("saved note id");
    let recalled = memory_result(&call(&fixture, &mut process, tool("recall", json!({"id": id}))).await);
    assert!(recalled.to_string().contains("offline memory"));
    let edited = memory_result(
        &call(
            &fixture,
            &mut process,
            tool("edit", json!({"id": id, "text": "updated"})),
        )
        .await,
    );
    assert_eq!(edited["edited"], true);

    let old_endpoint = endpoint(&fixture);
    let session = process.id().to_owned();
    process.stop().await.expect("stop and revoke the peer");
    let old_url = url::Url::parse(&old_endpoint).expect("fixture URL");
    let old_port = old_url.port().expect("explicit port");
    timeout(Duration::from_secs(2), async {
        while tokio::net::TcpStream::connect(("127.0.0.1", old_port)).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the stopped run closes its endpoint");

    let mut resumed = wb
        .start_local_acp(
            StartLocal::Resume { id: &session },
            &mut fixture.registry(),
            fixture.dir.path(),
        )
        .expect("resume with current approval");
    ready(&mut resumed).await;
    assert_ne!(endpoint(&fixture), old_endpoint);
    for hidden in ["terminal_run", "start_session", "do_app_action", "remember_elsewhere"] {
        let denied = call(&fixture, &mut resumed, tool(hidden, json!({}))).await;
        assert_eq!(denied["body"]["error"]["code"], -32602, "{hidden}");
    }
    let forgotten = memory_result(&call(&fixture, &mut resumed, tool("forget", json!({"id": id}))).await);
    assert_eq!(forgotten["deleted"], true);
    resumed.stop().await.expect("stop the resumed peer");
}

#[tokio::test]
async fn opposite_profiles_keep_off_empty_while_the_approved_peer_uses_memory() {
    let on = fixture(true);
    on.approve_profile(false, request(true, &["memory"]));
    let mut off = fixture(true);
    off.owner = on.owner;
    off.approve_profile(false, request(false, &["memory", "app", "terminal", "subsessions"]));
    let (wb, project) = desktop(&on);
    let mut with_tools = launch(&on, &wb, &project);
    let mut without_tools = launch(&off, &wb, &project);
    tokio::join!(ready(&mut with_tools), ready(&mut without_tools));
    let (on_answer, off_answer) = tokio::join!(
        call(&on, &mut with_tools, tool("recall", json!({}))),
        call(&off, &mut without_tools, tool("recall", json!({}))),
    );
    memory_result(&on_answer);
    assert_eq!(off_answer["status"], "no-server");
    assert!(off.trace().iter().any(|record| record["mcp"] == json!([])));
    with_tools.stop().await.expect("stop grant peer");
    without_tools.stop().await.expect("stop off peer");
}

#[tokio::test]
async fn unsupported_groups_and_http_capability_fail_closed() {
    for (groups, reason) in [
        (&["terminal"][..], "protected Desktop terminal"),
        (&["app", "memory", "terminal"][..], "protected Desktop terminal"),
        (&["subsessions"][..], "inherited grants"),
        (&["app", "memory", "subsessions"][..], "inherited grants"),
    ] {
        let fixture = fixture(true);
        fixture.approve_profile(false, request(true, groups));
        let (wb, project) = desktop(&fixture);
        let error = fixture
            .fresh_for_project(&wb, &project)
            .err()
            .expect("unavailable group is refused");
        assert!(error.contains(reason), "{error}");
        assert!(fixture.trace().is_empty());
    }
    for group in ["memory", "app"] {
        let fixture = fixture(false);
        fixture.approve_profile(false, request(true, &[group]));
        let (wb, project) = desktop(&fixture);
        let process = launch(&fixture, &wb, &project);
        assert!(process.wait().await.is_err());
        let saved = wb
            .custom_acp_history()
            .events(process.id())
            .expect("startup failure saved");
        assert!(format!("{saved:?}").contains("does not advertise authenticated ACP HTTP MCP support"));
        assert!(!fixture.trace().iter().any(|record| record["method"] == "session/new"));
    }
}

#[tokio::test]
async fn authenticated_local_callers_cannot_reach_subsessions_or_result_pages() {
    use crate::SessionAgent;
    use crate::orchestra::{self, Toolsets, tools};

    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory", "app"]));
    let (wb, project) = desktop(&fixture);
    let mut peer = launch(&fixture, &wb, &project);
    ready(&mut peer).await;

    let inventory = call(&fixture, &mut peer, json!({"method": "tools/list"})).await;
    let listed = inventory["body"]["result"]["tools"].as_array().expect("tool list");
    let subsessions = orchestra::definitions(
        Toolsets {
            crew: true,
            report: true,
            ..Toolsets::default()
        },
        false,
        crate::linked::SubsessionAgents::all(),
    );
    assert!(
        subsessions
            .iter()
            .any(|tool| tool["name"] == tools::READ_SESSION_RESULT)
    );
    for definition in subsessions {
        let name = definition["name"].as_str().expect("built-in tool name");
        assert!(listed.iter().all(|tool| tool["name"] != name), "{name}");
        let arguments = match name {
            tools::START => json!({"agent": "codex", "prompt": "Open a child."}),
            tools::READ_SESSION_RESULT => json!({"session_id": "child", "turn_end_seq": 1, "offset": 0}),
            _ => json!({}),
        };
        let denied = call(&fixture, &mut peer, tool(name, arguments)).await;
        assert_eq!(denied["body"]["error"]["code"], -32602, "{name}");
    }
    for target in [SessionAgent::Acp.as_str().to_owned(), fixture.id.to_string()] {
        let arguments = json!({"agent": target, "prompt": "Open a custom child."});
        let denied = call(&fixture, &mut peer, tool(tools::START, arguments)).await;
        assert_eq!(denied["body"]["error"]["code"], -32602, "{target}");
    }

    memory_result(&call(&fixture, &mut peer, tool("recall", json!({}))).await);
    memory_result(&call(&fixture, &mut peer, tool(orchestra::actions::FIND, json!({}))).await);
    peer.stop().await.expect("stop the peer");
}

#[tokio::test]
async fn authenticated_local_callers_cannot_reach_the_shared_terminal_tools() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory", "app"]));
    let (wb, project) = desktop(&fixture);
    wb.inner.config.lock().expect("fixture config").terminal = true;
    let mut peer = launch(&fixture, &wb, &project);
    ready(&mut peer).await;

    assert!(wb.terminal(peer.id(), "list", json!({}), false).await.is_err());
    let inventory = call(&fixture, &mut peer, json!({"method": "tools/list"})).await;
    let listed = inventory["body"]["result"]["tools"].as_array().expect("tool list");
    for name in crate::terminal::tools::NAMES {
        assert!(listed.iter().all(|tool| tool["name"] != name), "{name}");
        let denied = call(&fixture, &mut peer, tool(name, json!({}))).await;
        assert_eq!(denied["body"]["error"]["code"], -32602, "{name}");
    }
    memory_result(&call(&fixture, &mut peer, tool("recall", json!({}))).await);
    memory_result(&call(&fixture, &mut peer, tool(crate::orchestra::actions::FIND, json!({}))).await);
    peer.stop().await.expect("stop the peer");
}

#[tokio::test]
async fn profile_and_project_changes_revoke_existing_grants() {
    for revoke_profile in [true, false] {
        let fixture = fixture(true);
        fixture.approve_profile(true, request(true, &["memory"]));
        let (wb, project) = desktop(&fixture);
        let mut process = launch(&fixture, &wb, &project);
        ready(&mut process).await;
        memory_result(&call(&fixture, &mut process, tool("recall", json!({}))).await);
        if revoke_profile {
            fixture
                .registry()
                .revoke(fixture.id, fixture.owner)
                .expect("revoke in another registry");
        } else {
            wb.set_memory_sharing(&project, Sharing::Off)
                .expect("disable project memory");
        }
        let denied = call(&fixture, &mut process, tool("recall", json!({}))).await;
        assert_eq!(denied["status"], 401);
        process.stop().await.expect("stop revoked peer");
        let resumed = wb.start_local_acp(
            StartLocal::Resume { id: process.id() },
            &mut fixture.registry(),
            fixture.dir.path(),
        );
        if revoke_profile {
            assert!(resumed.is_err());
        } else {
            let mut resumed = resumed.expect("explicit project off allows resume without memory");
            ready(&mut resumed).await;
            assert_eq!(
                call(&fixture, &mut resumed, tool("recall", json!({}))).await["status"],
                "no-server"
            );
            resumed.stop().await.expect("stop the resumed peer");
        }
    }
}

#[tokio::test]
async fn signout_and_account_change_refuse_a_call_from_the_existing_peer() {
    for sign_out in [true, false] {
        let fixture = fixture(true);
        fixture.approve_profile(true, request(true, &["memory"]));
        let (wb, project) = desktop(&fixture);
        let mut process = launch(&fixture, &wb, &project);
        ready(&mut process).await;
        let mut command = tool("recall", json!({}));
        command["waitForAccount"] = json!(true);
        queue(&process, &command);
        wait_trace(&fixture, "mcp_pending").await;
        *fixture.host.0.lock().expect("owner lock") = (!sign_out).then(|| LocalScope {
            user: Uuid::new_v4(),
            installation: fixture.owner.installation,
        });
        std::fs::write(Path::new(&fixture.values["ACP_TRACE"]).with_extension("gate"), "go")
            .expect("release call gate");
        let answer = wait_trace(&fixture, "mcp_call").await;
        assert_eq!(answer["status"], 401);
        let _result = process.stop().await;
    }
}

#[tokio::test]
async fn stdout_eof_revokes_the_capability_before_the_peer_exits() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let mut process = launch(&fixture, &wb, &project);
    ready(&mut process).await;
    let mut command = tool("recall", json!({}));
    command["afterOutputEof"] = json!(true);
    queue(&process, &command);
    assert_eq!(wait_trace(&fixture, "mcp_eof").await["status"], 401);
    let _result = process.wait().await;
}

async fn wait_trace(fixture: &Fixture, key: &str) -> Value {
    timeout(Duration::from_secs(5), async {
        loop {
            if let Some(value) = fixture.trace().into_iter().find_map(|record| record.get(key).cloned()) {
                return value;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("peer reached the test gate")
}
