use super::*;
use crate::orchestra::actions::{DO, FIND};

const CURRENT: &str = "session.current";

#[tokio::test]
async fn approved_tool_groups_control_discovery_and_reads() {
    for (enabled, groups, app, memory) in [
        (false, &["app", "memory"][..], false, false),
        (true, &["app"][..], true, false),
        (true, &["memory"][..], false, true),
        (true, &["app", "memory"][..], true, true),
        (true, &["app", "memory"][..], true, false),
    ] {
        let fixture = fixture(true);
        fixture.approve_profile(false, request(enabled, groups));
        let (wb, project) = desktop(&fixture);
        if !memory {
            wb.config()
                .memory
                .expect("fixture memory")
                .set_enabled(false)
                .expect("turn off memory");
            if !enabled || !groups.contains(&"memory") {
                wb.inner.config.lock().expect("fixture config").memory = None;
            }
        }
        let mut peer = launch(&fixture, &wb, &project);
        ready(&mut peer).await;
        let listed = call(&fixture, &mut peer, json!({"method": "tools/list"})).await;
        if !enabled {
            assert_eq!(listed["status"], "no-server");
            assert_eq!(
                call(&fixture, &mut peer, tool(FIND, json!({}))).await["status"],
                "no-server"
            );
            peer.stop().await.expect("stop the disabled profile");
            continue;
        }
        let names = listed["body"]["result"]["tools"]
            .as_array()
            .expect("tool list")
            .iter()
            .map(|tool| tool["name"].as_str().expect("tool name"))
            .collect::<HashSet<_>>();
        let mut expected = HashSet::new();
        if app {
            expected.extend([FIND, DO]);
        }
        if memory {
            expected.extend(memory::NAMES);
        }
        assert_eq!(names, expected);
        let found = call(&fixture, &mut peer, tool(FIND, json!({}))).await;
        if app {
            let found = memory_result(&found);
            let actions = found["actions"].as_array().expect("scoped discovery");
            assert_eq!(actions.len(), 1);
            assert_eq!(actions[0]["id"], CURRENT);
            assert_eq!(actions[0]["tier"], "read");
            let filtered = memory_result(&call(&fixture, &mut peer, tool(FIND, json!({"query": "setting"}))).await);
            assert_eq!(filtered["actions"], json!([]));
            let result = memory_result(&call(&fixture, &mut peer, tool(DO, json!({"id": CURRENT}))).await);
            assert_eq!(
                result["result"],
                json!({"id": peer.id(), "title": "Offline", "projectId": project})
            );
        } else {
            assert_eq!(found["body"]["error"]["code"], -32602);
            let denied = call(&fixture, &mut peer, tool(DO, json!({"id": CURRENT}))).await;
            assert_eq!(denied["body"]["error"]["code"], -32602);
        }
        let recalled = call(&fixture, &mut peer, tool("recall", json!({}))).await;
        if memory {
            memory_result(&recalled);
        } else {
            assert_eq!(recalled["body"]["error"]["code"], -32602);
        }
        peer.stop().await.expect("stop the approved peer");
    }
}

#[tokio::test]
async fn session_current_binds_the_project_without_an_ungranted_memory_identity() {
    for groups in [&["app"][..], &["app", "memory"][..]] {
        let fixture = fixture(true);
        fixture.approve_profile(false, request(true, groups));
        let git = fixture.dir.path().join(".git");
        std::fs::create_dir(&git).expect("create Git metadata");
        std::fs::write(
            git.join("config"),
            "[remote \"origin\"]\nurl = https://example.invalid/one\nurl = https://example.invalid/two\n",
        )
        .expect("write ambiguous origins");
        let (wb, project) = desktop(&fixture);
        if groups.contains(&"memory") {
            wb.set_memory_sharing(&project, Sharing::Off)
                .expect("turn off project memory");
        }
        let mut peer = launch(&fixture, &wb, &project);
        ready(&mut peer).await;
        let current = memory_result(&call(&fixture, &mut peer, tool(DO, json!({"id": CURRENT}))).await);
        assert_eq!(
            current["result"],
            json!({"id": peer.id(), "title": "Offline", "projectId": project}),
        );
        let denied = call(&fixture, &mut peer, tool("recall", json!({}))).await;
        assert_eq!(denied["body"]["error"]["code"], -32602);
        peer.stop().await.expect("stop the app grant");

        if groups.contains(&"memory") {
            wb.set_memory_sharing(&project, Sharing::Shared)
                .expect("enable project memory");
            let refused = fixture
                .fresh_for_project(&wb, &project)
                .err()
                .expect("refuse ambiguous origins");
            assert!(refused.contains("one direct origin"), "{refused}");

            wb.inner.config.lock().expect("fixture config").memory = None;
            let refused = fixture
                .fresh_for_project(&wb, &project)
                .err()
                .expect("refuse unavailable memory");
            assert!(refused.contains("memory policy is unavailable"), "{refused}");

            let db = rusqlite::Connection::open(fixture.store_path()).expect("open fixture history");
            db.execute(
                "update project_memory_sharing set sharing = 'unknown' where project_id = ?1",
                [&project],
            )
            .expect("set a policy this build cannot read");
            let refused = fixture
                .fresh_for_project(&wb, &project)
                .err()
                .expect("refuse unknown policy");
            assert!(refused.contains("memory policy is unknown"), "{refused}");
        }
    }
}

#[tokio::test]
async fn local_callers_cannot_target_other_sessions_or_exchange_grants() {
    let app = fixture(true);
    app.approve_profile(false, request(true, &["app"]));
    let mut memory_peer = fixture(true);
    memory_peer.owner = app.owner;
    memory_peer.approvals = app.approvals.clone();
    memory_peer.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&app);
    let other = wb
        .store()
        .add_project(memory_peer.dir.path(), 1)
        .expect("register another project");
    let mut one = launch(&app, &wb, &project);
    let mut two = launch(&memory_peer, &wb, &other.id);
    tokio::join!(ready(&mut one), ready(&mut two));

    for hidden in [
        "session.list",
        "project.list",
        "session.archive",
        "window.read",
        "setting.get",
        "app.undo",
    ] {
        let denied = call(&app, &mut one, tool(DO, json!({"id": hidden}))).await;
        assert_eq!(denied["body"]["result"]["isError"], true, "{hidden}");
    }
    for args in [json!({"sessionId": two.id()}), json!({"projectId": other.id})] {
        let denied = call(&app, &mut one, tool(DO, json!({"id": CURRENT, "args": args}))).await;
        assert_eq!(denied["body"]["result"]["isError"], true);
    }

    let (cross_one, cross_two) = tokio::join!(
        call(
            &app,
            &mut one,
            json!({"method": "tools/list", "endpoint": endpoint(&memory_peer)})
        ),
        call(
            &memory_peer,
            &mut two,
            json!({"method": "tools/list", "endpoint": endpoint(&app)})
        ),
    );
    assert_eq!(cross_one["status"], 401);
    assert_eq!(cross_two["status"], 401);

    let mut registry = app.registry();
    registry
        .edit(app.id, app.owner, app.profile(false, request(true, &["app", "memory"])))
        .expect("request expanded authority");
    assert!(registry.resolve(app.id, app.owner).is_none());
    assert!(
        wb.custom_acp_history()
            .select(SessionIdentity::Acp(app.id), &mut registry)
            .is_err()
    );
    assert_eq!(
        call(&app, &mut one, tool(DO, json!({"id": CURRENT}))).await["status"],
        401
    );
    memory_result(&call(&memory_peer, &mut two, tool("recall", json!({}))).await);

    let review = registry.review(app.id, app.owner).expect("review the expansion");
    registry
        .approve(app.id, app.owner, review)
        .expect("approve the expansion");
    let mut fresh = launch(&app, &wb, &project);
    ready(&mut fresh).await;
    memory_result(&call(&app, &mut fresh, tool(DO, json!({"id": CURRENT}))).await);
    memory_result(&call(&app, &mut fresh, tool("recall", json!({}))).await);
    one.stop().await.expect("stop the revoked peer");
    two.stop().await.expect("stop the separate grant");
    fresh.stop().await.expect("stop the expanded grant");
}

#[tokio::test]
async fn app_results_require_the_live_claim_and_project_at_delivery() {
    for withdrawal in [Withdrawal::Project, Withdrawal::Claim] {
        revoke_before_delivery(withdrawal);
    }
}

#[tokio::test]
async fn combined_grant_withholds_session_current_when_memory_changes_during_delivery() {
    revoke_before_delivery(Withdrawal::Memory);
}

enum Withdrawal {
    Project,
    Claim,
    Memory,
}

fn revoke_before_delivery(withdrawal: Withdrawal) {
    let fixture = fixture(true);
    let groups = match withdrawal {
        Withdrawal::Project | Withdrawal::Claim => &["app"][..],
        Withdrawal::Memory => &["app", "memory"][..],
    };
    fixture.approve_profile(false, request(true, groups));
    let (wb, project) = desktop(&fixture);
    let history = wb.custom_acp_history();
    let mut profiles = fixture.registry();
    let selection = history
        .select(SessionIdentity::Acp(fixture.id), &mut profiles)
        .expect("select approval");
    let start = history.prepare(selection, &mut profiles).expect("prepare fixture");
    let (_stop, stopping) = watch::channel(false);
    let tool_grant::Setup::Granted { mut pending, .. } =
        tool_grant::Pending::prepare(&wb, &start, &project, fixture.dir.path(), stopping)
            .expect("prepare granted actions")
    else {
        panic!("expected a scoped grant")
    };
    let run = Arc::new(
        history
            .record_start(&start, &project, "Current session")
            .expect("record a claim"),
    );
    pending.bind_run(run.clone());
    let (bound, _) = pending.activate().expect("activate the authenticated endpoint");
    let capability = bound.test_capability();
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": DO, "arguments": {"id": CURRENT}
    }});
    let request = request.as_object().expect("request object");
    let answer = capability.authorized(|| {
        let result = capability.test_rpc(request.clone());
        assert!(matches!(&result, tool_grant::Answer::Rpc(body) if body["result"]["isError"] == false));
        match withdrawal {
            Withdrawal::Claim => history.finish(&run).expect("release the claim before delivery"),
            Withdrawal::Project => {
                wb.store()
                    .remove_project(&project)
                    .expect("unregister the project before delivery");
            }
            Withdrawal::Memory => {
                let memory = wb.config().memory.expect("fixture memory");
                capability.test_stall_project_check(1, move || {
                    memory.set_enabled(false).expect("disable memory during delivery");
                    memory.set_enabled(true).expect("enable a new memory interval");
                });
            }
        }
        result
    });
    assert!(matches!(answer, tool_grant::Answer::Withheld));
    assert!(!capability.active(), "withdrawal revokes the endpoint");
    assert!(matches!(
        capability.answer(request.clone()),
        tool_grant::Answer::Revoked
    ));
    let recall = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
        "name": "recall", "arguments": {}
    }});
    assert!(matches!(
        capability.answer(recall.as_object().expect("recall request").clone()),
        tool_grant::Answer::Revoked
    ));
}
