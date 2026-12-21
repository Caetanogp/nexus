use super::*;

pub mod current_session;

use crate::local_acp::memory_tools::{MEMORY_UNAVAILABLE, TURN_OFF_TOOLS};

fn approved_memory() -> (Fixture, Workbench, nexus_agent_memory::Store, String) {
    approved_memory_fixture(Fixture::new())
}

fn approved_memory_fixture(mut fixture: Fixture) -> (Fixture, Workbench, nexus_agent_memory::Store, String) {
    fixture.values.insert("ACP_MEMORY".into(), "1".into());
    fixture.approve_profile(false, Some(&["memory"]));
    let store = nexus_agent_memory::Store::new(fixture.dir.path().join("memory"));
    store.set_enabled(true).expect("enable fixture memory");
    let wb = fixture.workbench_with_memory(Some(store.clone()));
    let project = wb
        .store()
        .add_project(fixture.dir.path(), now_ms())
        .expect("register the fixture project");
    (fixture, wb, store, project.id)
}

async fn call(process: &mut LocalProcess, fixture: &Fixture, script: &str) -> Value {
    process.prompt(script.into()).expect("ask the fake peer to call MCP");
    turn(process, TurnStatus::Completed).await;
    fixture
        .trace()
        .into_iter()
        .rev()
        .find(|row| row.get("memory_status").is_some())
        .expect("the fake peer recorded its MCP response")
}

#[runtime_test(flavor = "current_thread")]
pub async fn approved_memory_can_save_a_note() {
    let (fixture, wb, store, project) = approved_memory();
    let mut process = fixture
        .try_fresh_in(&wb, &project)
        .await
        .expect("start the approved peer");
    ready(&mut process).await;

    let listed = call(&mut process, &fixture, "memory-list").await;
    assert_eq!(listed["memory_status"], 200);
    let names: std::collections::BTreeSet<_> = listed["memory_response"]["result"]["tools"]
        .as_array()
        .expect("MCP tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect();
    assert_eq!(
        names,
        nexus_agent_memory::tools::NAMES
            .into_iter()
            .chain(crate::orchestra::actions::NAMES)
            .collect()
    );

    let saved = call(&mut process, &fixture, "memory-remember").await;
    assert_eq!(saved["memory_status"], 200);
    assert_eq!(saved["memory_response"]["result"]["isError"], false);
    let entries = store.all_entries().expect("read the fixture store").entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].text, "Memory from the local ACP peer");
    process.stop().await.expect("stop the fixture peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn enabled_tools_require_the_memory_group() {
    let fixture = Fixture::new();
    fixture.approve_profile(false, Some(&[]));
    let wb = fixture.workbench();

    assert_eq!(fixture.try_fresh(&wb).await.err().as_deref(), Some(TURN_OFF_TOOLS));
    assert!(fixture.trace().is_empty());
}

#[runtime_test(flavor = "current_thread")]
pub async fn a_second_tool_group_refuses_the_entire_launch() {
    let fixture = Fixture::new();
    fixture.approve_profile(false, Some(&["memory", "app"]));
    let wb = fixture.workbench();

    assert_eq!(fixture.try_fresh(&wb).await.err().as_deref(), Some(TURN_OFF_TOOLS));
    assert!(fixture.trace().is_empty());
}

#[runtime_test(flavor = "current_thread")]
pub async fn withdrawn_memory_approval_refuses_a_selected_launch() {
    let (fixture, wb, _, project) = approved_memory();
    let mut profiles = fixture.registry();
    let selection = wb
        .custom_acp_history()
        .select(SessionIdentity::Acp(fixture.id), &mut profiles)
        .expect("select the approved profile");
    fixture
        .registry()
        .revoke(fixture.id, fixture.owner)
        .expect("withdraw the approval");

    let result = wb
        .start_local_acp_fixture(
            StartLocal::Fresh {
                selection,
                project_id: &project,
                title: "Offline",
            },
            &mut profiles,
            fixture.dir.path(),
        )
        .await;
    assert_eq!(
        result.err().as_deref(),
        Some("Approve this local ACP profile before starting a session.")
    );
    assert!(fixture.trace().is_empty());
}

#[runtime_test(flavor = "current_thread")]
pub async fn dispatch_refuses_a_token_after_the_reviewed_approval_is_replaced() {
    let (fixture, wb, store, project) = approved_memory();
    let mut process = fixture
        .try_fresh_in(&wb, &project)
        .await
        .expect("start the approved peer");
    ready(&mut process).await;
    assert_eq!(call(&mut process, &fixture, "memory-list").await["memory_status"], 200);

    let mut profiles = fixture.registry();
    profiles
        .revoke(fixture.id, fixture.owner)
        .expect("withdraw the running approval");
    let review = profiles
        .review(fixture.id, fixture.owner)
        .expect("review the same profile again");
    profiles
        .approve(fixture.id, fixture.owner, review)
        .expect("approve a new revision");

    assert_eq!(
        call(&mut process, &fixture, "memory-remember").await["memory_status"],
        401
    );
    assert_eq!(
        call(&mut process, &fixture, "session-current").await["memory_status"],
        401
    );
    assert!(store.all_entries().expect("read the fixture store").entries.is_empty());
    process.stop().await.expect("stop the fixture peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn parallel_memory_requests_succeed_during_a_registry_write_transaction() {
    let (fixture, wb, _, project) = approved_memory();
    let mut process = fixture
        .try_fresh_in(&wb, &project)
        .await
        .expect("start the approved peer");
    ready(&mut process).await;
    let writer = rusqlite::Connection::open(fixture.dir.path().join("approvals.db")).expect("open writer");
    writer
        .execute_batch("begin immediate")
        .expect("reserve a registry write");
    let reply = call(&mut process, &fixture, "memory-parallel").await;
    assert_eq!(reply["memory_response"], json!([200, 200]));
    writer.execute_batch("rollback").expect("release the registry writer");
    process.stop().await.expect("stop the fixture peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn a_memory_token_cannot_start_a_subsession() {
    let (fixture, wb, _, project) = approved_memory();
    let mut process = fixture
        .try_fresh_in(&wb, &project)
        .await
        .expect("start the approved peer");
    ready(&mut process).await;
    let reply = call(&mut process, &fixture, "memory-unknown").await;
    assert_eq!(reply["memory_response"]["error"]["code"], -32602);
    assert_eq!(
        reply["memory_response"]["error"]["message"],
        "Unknown tool: start_session"
    );
    assert!(wb.store().threads(SCOPE).expect("read built-in sessions").is_empty());
    process.stop().await.expect("stop the fixture peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn a_stopped_peer_loses_its_memory_token() {
    let (fixture, wb, _, project) = approved_memory();
    let mut process = fixture
        .try_fresh_in(&wb, &project)
        .await
        .expect("start the approved peer");
    ready(&mut process).await;
    assert_eq!(call(&mut process, &fixture, "memory-list").await["memory_status"], 200);
    let grant = process.control.memory.as_ref().expect("memory access").grant().clone();
    process.stop().await.expect("stop the fixture peer");
    let response = call_with_grant(&wb, grant, "tools/list", json!({})).await;
    assert_eq!(response.status(), 401);
}

async fn call_with_grant(
    wb: &Workbench,
    grant: crate::orchestra::Grant,
    method: &str,
    params: Value,
) -> reqwest::Response {
    let port = wb.orchestra().await.expect("loopback server");
    nexus_client::install_tls();
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("MCP client")
        .post(format!("http://127.0.0.1:{port}/mcp/{}", grant.agent_id))
        .bearer_auth(grant.token)
        .header("Content-Type", "application/json")
        .body(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string())
        .send()
        .await
        .expect("call with the fixture peer's token")
}

#[runtime_test(flavor = "current_thread")]
pub async fn enabling_memory_after_launch_does_not_grant_store_access() {
    let (fixture, wb, store, project) = approved_memory();
    store.set_enabled(false).expect("disable memory before launch");
    let mut process = fixture
        .try_fresh_in(&wb, &project)
        .await
        .expect("start the approved peer");
    ready(&mut process).await;
    store.set_enabled(true).expect("enable memory after launch");
    let reply = call(&mut process, &fixture, "memory-remember").await;
    let result = &reply["memory_response"]["result"];
    assert_eq!(result["isError"], true);
    let error: Value = serde_json::from_str(result["content"][0]["text"].as_str().expect("error text"))
        .expect("machine-readable memory refusal");
    assert_eq!(error["message"], MEMORY_UNAVAILABLE);
    process.stop().await.expect("stop the fixture peer");
}

/// D106: project memory doesn't follow the person's local switch. With local memory off, the run reaches the synced
/// project's notes and no local note.
#[runtime_test(flavor = "current_thread")]
pub async fn with_local_memory_off_the_tools_reach_only_the_project() {
    use nexus_agent_memory::project::{Access, ProjectCache, ProjectNote};
    let (fixture, wb, store, project) = approved_memory();
    store.set_enabled(false).expect("local memory off");
    let cache = ProjectCache::path(&fixture.dir.path().join("projects"), "gateway|person|org", "prj_1");
    let mut synced = ProjectCache::open(&cache).expect("open the project cache");
    let generation = synced.generation().expect("generation");
    synced.set_access(generation, Access::Write).expect("write access");
    synced.observe_memory_generation(1).expect("memory generation");
    let note = ProjectNote {
        id: "p1".into(),
        revision: 1,
        title: "Release steps".into(),
        body: "Tag, then publish.".into(),
        tags: Vec::new(),
        created_at: String::new(),
        updated_at: String::new(),
        created_by: None,
        updated_by: None,
    };
    synced
        .apply_snapshot_then_changes(generation, &[note], &[], "c0")
        .expect("sync");
    let instance = synced.instance().expect("read instance").expect("an instance");
    crate::project_memory_launch::set_project(
        &project,
        Some(crate::project_memory_launch::ProjectMemoryLaunch::Ready {
            off: false,
            cache: cache.clone(),
            name: "Atlas".into(),
            instance,
        }),
    );
    let mut process = fixture
        .try_fresh_in(&wb, &project)
        .await
        .expect("start the approved peer");
    ready(&mut process).await;

    let recalled = call(&mut process, &fixture, "memory-recall").await;
    let result = &recalled["memory_response"]["result"];
    assert_eq!(result["isError"], false, "{result}");
    let notes: Value = serde_json::from_str(result["content"][0]["text"].as_str().expect("recall text")).expect("JSON");
    assert_eq!(notes[0]["id"], "p1");
    assert_eq!(notes[0]["scope"], "project");

    let saved = call(&mut process, &fixture, "memory-remember").await;
    assert_eq!(saved["memory_response"]["result"]["isError"], false, "{saved}");
    assert_eq!(
        ProjectCache::open(&cache).expect("reopen").pending().expect("pending"),
        1
    );
    store.set_enabled(true).expect("read local notes");
    assert!(store.all_entries().expect("read the local store").entries.is_empty());
    crate::project_memory_launch::set_project(&project, None);
    process.stop().await.expect("stop the fixture peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn a_project_cannot_supply_the_memory_policy_for_another_checkout() {
    let (fixture, wb, _, project) = approved_memory();
    let outside = tempfile::tempdir().expect("unrelated checkout");
    let result = fixture.try_fresh_at(&wb, &project, outside.path()).await;
    assert_eq!(
        result.err().as_deref(),
        Some(crate::local_acp::memory_tools::project::OUTSIDE_PROJECT)
    );
    assert!(fixture.trace().is_empty());
}

#[runtime_test(flavor = "current_thread")]
pub async fn a_review_worktree_saves_memory_to_its_repository() {
    let (fixture, wb, store, project) = approved_memory();
    let repo = fixture.dir.path();
    let review = repo.join("reviews/pr-42");
    std::fs::create_dir_all(review.parent().expect("review root")).expect("create the review root");
    let git = |args: &[&str]| {
        let status = crate::process::command("git")
            .current_dir(repo)
            .args(args)
            .status()
            .expect("run Git");
        assert!(status.success(), "{args:?}");
    };
    git(&["init", "--quiet"]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.test",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        "Fixture",
    ]);
    git(&[
        "worktree",
        "add",
        "--quiet",
        "--detach",
        review.to_str().expect("UTF-8 review path"),
    ]);
    let mut process = fixture
        .try_fresh_at(&wb, &project, &review)
        .await
        .expect("start the review peer");
    ready(&mut process).await;
    let reply = call(&mut process, &fixture, "memory-remember").await;
    assert_eq!(reply["memory_response"]["result"]["isError"], false);
    let expected = nexus_agent_memory::Repository::discover(repo)
        .expect("repository identity")
        .scope();
    let entries = store.all_entries().expect("read saved repository memory").entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].scope, expected);
    process.stop().await.expect("stop the fixture peer");
}
