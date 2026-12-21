use super::*;

async fn action(process: &mut LocalProcess, fixture: &Fixture, script: &str) -> (bool, Value) {
    let reply = call(process, fixture, script).await;
    assert_eq!(reply["memory_status"], 200);
    let result = &reply["memory_response"]["result"];
    let is_error = result["isError"].as_bool().expect("MCP error flag");
    let value = serde_json::from_str(result["content"][0]["text"].as_str().expect("action JSON"))
        .expect("decode the MCP result");
    (is_error, value)
}

#[runtime_test(flavor = "current_thread")]
pub async fn action_discovery_lists_only_the_current_session_read() {
    let (fixture, wb, _, project) = approved_memory();
    let mut process = fixture.try_fresh_in(&wb, &project).await.expect("start the peer");
    ready(&mut process).await;

    let (is_error, result) = action(&mut process, &fixture, "session-find").await;
    assert!(!is_error);
    let actions = result["actions"].as_array().expect("action catalog");
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0]["id"], "session.current");
    assert_eq!(actions[0]["tier"], "read");
    process.stop().await.expect("stop the peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn each_authenticated_peer_reads_its_own_session() {
    let mut fixture = Fixture::new();
    fixture.values.insert("ACP_UNIQUE_NATIVE".into(), "1".into());
    let (fixture, wb, _, project) = approved_memory_fixture(fixture);
    let start = async |title: &str| {
        let mut profiles = fixture.registry();
        let selection = wb
            .custom_acp_history()
            .select(SessionIdentity::Acp(fixture.id), &mut profiles)
            .expect("select fixture approval");
        wb.start_local_acp_fixture(
            StartLocal::Fresh {
                selection,
                project_id: &project,
                title,
            },
            &mut profiles,
            fixture.dir.path(),
        )
        .await
        .expect("start the peer")
    };
    let mut first = start("First session").await;
    let mut second = start("Second session").await;
    for process in [&mut first, &mut second] {
        event(
            process,
            |item| matches!(item, LocalEvent::Ready { native_id, .. } if native_id.starts_with("sample-")),
        )
        .await;
    }

    for (process, title) in [(&mut first, "First session"), (&mut second, "Second session")] {
        let (is_error, result) = action(process, &fixture, "session-current").await;
        assert!(!is_error);
        assert_eq!(
            result,
            json!({
                "status": "done",
                "result": {"id": process.id(), "title": title, "projectId": project},
            })
        );
    }
    first.stop().await.expect("stop the first peer");
    second.stop().await.expect("stop the second peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn the_old_bearer_cannot_read_after_its_history_claim_is_replaced() {
    let (fixture, wb, _, project) = approved_memory();
    let mut process = fixture.try_fresh_in(&wb, &project).await.expect("start the peer");
    ready(&mut process).await;
    let grant = process.control.memory.as_ref().expect("memory access").grant().clone();
    let db = rusqlite::Connection::open(fixture.store_path()).expect("open history for the claim test");
    let original: Vec<u8> = db
        .query_row(
            "select run_token from custom_threads where id=?1",
            [process.id()],
            |row| row.get(0),
        )
        .expect("read the first claim");
    // Leave the peer and its HTTP grant active while simulating a new history claim.
    db.execute(
        "update custom_threads set run_token=?2 where id=?1",
        rusqlite::params![process.id(), Uuid::new_v4().as_bytes()],
    )
    .expect("replace the claim");
    let response = call_with_grant(
        &wb,
        grant,
        "tools/call",
        json!({
            "name": crate::orchestra::actions::DO,
            "arguments": {"id": "session.current"},
        }),
    )
    .await;
    db.execute(
        "update custom_threads set run_token=?2 where id=?1",
        rusqlite::params![process.id(), original],
    )
    .expect("restore the live peer's claim for cleanup");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("read the MCP response");
    assert_eq!(body["result"]["isError"], true);
    let error: Value = serde_json::from_str(body["result"]["content"][0]["text"].as_str().expect("error response"))
        .expect("decode the MCP refusal");
    assert_eq!(error["message"], "Unknown custom session.");
    process.stop().await.expect("stop the peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn unrelated_queries_do_not_list_a_local_action() {
    let (fixture, wb, _, project) = approved_memory();
    let mut process = fixture.try_fresh_in(&wb, &project).await.expect("start the peer");
    ready(&mut process).await;
    assert_eq!(
        action(&mut process, &fixture, "session-find-unrelated").await,
        (false, json!({"actions": []})),
    );
    process.stop().await.expect("stop the peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn null_query_lists_the_available_local_action() {
    let (fixture, wb, _, project) = approved_memory();
    let mut process = fixture.try_fresh_in(&wb, &project).await.expect("start the peer");
    ready(&mut process).await;
    let (is_error, result) = action(&mut process, &fixture, "session-find-null").await;
    assert!(!is_error);
    assert_eq!(result["actions"][0]["id"], "session.current");
    process.stop().await.expect("stop the peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn non_text_query_returns_the_shared_input_error() {
    let (fixture, wb, _, project) = approved_memory();
    let mut process = fixture.try_fresh_in(&wb, &project).await.expect("start the peer");
    ready(&mut process).await;
    let (is_error, error) = action(&mut process, &fixture, "session-find-number").await;
    assert!(is_error);
    assert_eq!(error["code"], "bad_input");
    assert_eq!(error["message"], "query is text.");
    process.stop().await.expect("stop the peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn the_memory_grant_refuses_another_app_action() {
    let (fixture, wb, _, project) = approved_memory();
    let mut process = fixture.try_fresh_in(&wb, &project).await.expect("start the peer");
    ready(&mut process).await;

    let (is_error, error) = action(&mut process, &fixture, "session-other").await;
    assert!(is_error);
    assert_eq!(error["code"], "unknown_action");
    process.stop().await.expect("stop the peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn current_session_refuses_a_caller_supplied_target() {
    let (fixture, wb, _, project) = approved_memory();
    let mut process = fixture.try_fresh_in(&wb, &project).await.expect("start the peer");
    ready(&mut process).await;

    let (is_error, error) = action(&mut process, &fixture, "session-target").await;
    assert!(is_error);
    assert_eq!(error["code"], "bad_input");
    process.stop().await.expect("stop the peer");
}
