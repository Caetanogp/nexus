use super::*;

fn activate(fixture: &Fixture, wb: &Workbench, project: &str) -> (tool_grant::Bound, Vec<Value>, watch::Sender<bool>) {
    let history = wb.custom_acp_history();
    let mut profiles = fixture.registry();
    let selection = history
        .select(SessionIdentity::Acp(fixture.id), &mut profiles)
        .expect("select the approved fixture");
    let start = history.prepare(selection, &mut profiles).expect("prepare fixture");
    let (stop, stopping) = watch::channel(false);
    let tool_grant::Setup::Granted { pending, .. } =
        tool_grant::Pending::prepare(wb, &start, project, fixture.dir.path(), stopping).expect("prepare memory grant")
    else {
        panic!("expected pending memory grant");
    };
    let (bound, entries) = pending.activate().expect("activate the grant");
    (bound, entries, stop)
}

#[tokio::test]
async fn temporary_project_lookup_failure_returns_503_and_the_same_grant_recovers() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let unrelated = tempfile::tempdir().expect("unrelated project fixture");
    let target = unrelated.path().join("target");
    let alias = unrelated.path().join("alias");
    std::fs::create_dir(&target).expect("create alias target");
    std::os::unix::fs::symlink(&target, &alias).expect("create registered alias");
    wb.store().add_project(&alias, 1).expect("register alias");
    let mut process = launch(&fixture, &wb, &project);
    ready(&mut process).await;
    std::fs::remove_dir(&target).expect("make the registered alias temporarily unavailable");

    let refused = call(
        &fixture,
        &mut process,
        tool("remember", json!({"text": "must not run"})),
    )
    .await;
    assert_eq!(refused["status"], 503);

    std::fs::create_dir(&target).expect("restore the alias target");
    let recalled = memory_result(&call(&fixture, &mut process, tool("recall", json!({}))).await);
    assert!(!recalled.to_string().contains("must not run"));
    process.stop().await.expect("stop the recovered grant");
}

#[tokio::test]
async fn checkout_change_refuses_write_commit_or_withholds_an_admitted_write() {
    use http_body_util::BodyExt;

    for change_before_commit in [false, true] {
        let fixture = fixture(true);
        fixture.approve_profile(false, request(true, &["memory"]));
        let root = fixture.dir.path();
        std::fs::create_dir(root.join(".git")).expect("create fixture Git metadata");
        let config = root.join(".git/config");
        std::fs::write(
            &config,
            "[remote \"origin\"]\nurl = https://example.invalid/project/one.git\n",
        )
        .expect("write approved Git identity");
        let (wb, project) = desktop(&fixture);
        let (bound, _, _stop) = activate(&fixture, &wb, &project);
        let capability = bound.test_capability();
        let message = json!({
            "jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": {"name": "remember", "arguments": {"text": "one admitted write"}},
        });
        let message = message.as_object().expect("RPC object");
        let replace_origin = || {
            std::fs::write(
                &config,
                "[remote \"origin\"]\nurl = https://example.invalid/project/two.git\n",
            )
            .expect("change the Git identity");
        };
        let answer = capability.authorized(|| {
            if change_before_commit {
                replace_origin();
            }
            let result = capability.test_rpc(message.clone());
            if !change_before_commit {
                replace_origin();
            }
            result
        });
        let refused = crate::orchestra::http::local_answer(answer);
        assert_eq!(refused.status(), 409);
        let body = refused.into_body().collect().await.expect("read refusal").to_bytes();
        assert!(String::from_utf8_lossy(&body).contains("Check whether the operation took effect before retrying."));
        assert!(matches!(
            capability.answer(message.clone()),
            tool_grant::Answer::Revoked
        ));

        let store = wb.config().memory.expect("fixture memory store");
        let notes = store.entries_with_issues(None).expect("read committed memory").entries;
        assert_eq!(
            notes.iter().filter(|entry| entry.text == "one admitted write").count(),
            usize::from(!change_before_commit)
        );
    }
}

#[tokio::test]
async fn a_new_owner_epoch_rejects_a_selected_launch_and_an_unused_grant() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let history = wb.custom_acp_history();
    let mut profiles = fixture.registry();
    let select = |profiles: &mut Profiles| {
        history
            .select(SessionIdentity::Acp(fixture.id), profiles)
            .expect("select the approved fixture")
    };
    let selection = select(&mut profiles);
    let unused_selection = select(&mut profiles);
    let planned_selection = select(&mut profiles);
    let start = history.prepare(selection, &mut profiles).expect("prepare fixture");
    let (_stop, stopping) = watch::channel(false);
    let tool_grant::Setup::Granted { pending, .. } =
        tool_grant::Pending::prepare(&wb, &start, &project, fixture.dir.path(), stopping)
            .expect("prepare memory grant")
    else {
        panic!("expected pending memory grant");
    };
    let (bound, _) = pending.activate().expect("activate the grant");
    let (planned, target) = history
        .plan_launch(
            StartLocal::Fresh {
                selection: planned_selection,
                project_id: &project,
                title: "Offline",
            },
            &mut profiles,
        )
        .expect("plan the launch before withdrawal");
    // The account is the same after sign-in, but it has a new epoch.
    fixture.host.3.fetch_add(1, std::sync::atomic::Ordering::Release);
    assert!(
        history
            .launch(&planned, target, |_, _| panic!("stale launch ran"))
            .is_err()
    );
    assert!(history.prepare(unused_selection, &mut profiles).is_err());

    let capability = bound.test_capability();
    assert!(matches!(
        capability.authorized(|| panic!("old grant ran")),
        tool_grant::Answer::Revoked
    ));
}

#[tokio::test]
async fn a_peer_cannot_queue_unlimited_requests_behind_a_held_owner_lock() {
    use crate::orchestra::http::MAX_IN_FLIGHT;

    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let (bound, entries, _stop) = activate(&fixture, &wb, &project);
    let capability = bound.test_capability();
    let endpoint = entries[0]["url"].as_str().expect("bound endpoint");
    let authorization = entries[0]["headers"][0]["value"].as_str().expect("grant authorization");
    nexus_client::install_tls();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .expect("loopback fixture client");
    let ping = || async {
        client
            .post(endpoint)
            .header("Authorization", authorization)
            .json(&json!({"jsonrpc": "2.0", "method": "ping", "id": 1}))
            .send()
            .await
            .expect("local endpoint answered")
            .status()
            .as_u16()
    };

    let host = fixture.host.clone();
    let (locked, entered) = tokio::sync::oneshot::channel();
    let (release, unblock) = std::sync::mpsc::channel();
    let locker = std::thread::spawn(move || {
        let _owner = host.0.lock().expect("hold the fixture owner lock");
        locked.send(()).expect("signal lock acquisition");
        unblock
            .recv_timeout(Duration::from_secs(5))
            .expect("release the owner lock");
    });
    entered.await.expect("wait for the held lock");
    let flights = (0..MAX_IN_FLIGHT).map(|_| capability.flight()).collect::<Vec<_>>();
    let excess = ping().await;
    drop(flights);
    let refused = futures::future::join_all((0..MAX_IN_FLIGHT).map(|_| ping())).await;
    release.send(()).expect("unblock admitted requests");
    locker.join().expect("join fixture lock holder");

    assert_eq!(excess, 429);
    assert_eq!(refused, vec![503; MAX_IN_FLIGHT]);
    assert_eq!(ping().await, 200);
}

#[tokio::test]
async fn changing_the_memory_enable_interval_during_lookup_revokes_the_grant() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let (bound, _, _stop) = activate(&fixture, &wb, &project);
    let store = wb.config().memory.expect("fixture memory store");
    let answer = bound.test_capability().test_stalled_path_lookup(|| {
        store.set_enabled(false).expect("disable fixture memory");
        store.set_enabled(true).expect("reenable fixture memory");
    });
    assert!(matches!(answer, tool_grant::Answer::Revoked));
}

#[tokio::test]
async fn recall_is_withheld_when_memory_enable_interval_changes_during_delivery() {
    change_memory_interval_during_delivery(false).await;
}

#[tokio::test]
async fn committed_write_is_withheld_when_memory_enable_interval_changes_during_delivery() {
    change_memory_interval_during_delivery(true).await;
}

async fn change_memory_interval_during_delivery(write: bool) {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let (bound, _, _stop) = activate(&fixture, &wb, &project);
    let store = wb.config().memory.expect("fixture memory");
    store
        .remember(
            nexus_agent_memory::Scope::Shared,
            nexus_agent_memory::Source::Person,
            "note from the original enable interval",
        )
        .expect("seed the original note");

    let command = if write {
        tool("remember", json!({"text": "admitted before delivery"}))
    } else {
        tool("recall", json!({}))
    };
    let mut request = command.as_object().expect("tool call").clone();
    request.insert("jsonrpc".into(), json!("2.0"));
    request.insert("id".into(), json!(1));

    let capability = bound.test_capability();
    let (entered, paused) = tokio::sync::oneshot::channel();
    let (resume, proceed) = std::sync::mpsc::channel();
    let delivery = if write { 3 } else { 2 };
    capability.test_stall_project_check(delivery, move || {
        entered.send(()).expect("pause the delivery project check");
        proceed
            .recv_timeout(Duration::from_secs(3))
            .expect("resume the delivery check");
    });
    let in_flight = capability.clone();
    let work = tokio::task::spawn_blocking(move || in_flight.answer(request));
    timeout(Duration::from_secs(2), paused)
        .await
        .expect("reach the delivery check")
        .expect("signal the delivery checkpoint");
    let notes = store.entries(None).expect("read notes before changing policy");
    assert_eq!(notes.len(), if write { 2 } else { 1 });
    store.set_enabled(false).expect("disable global memory");
    store.set_enabled(true).expect("start a new enable interval");
    resume.send(()).expect("continue delivery");

    let answer = timeout(Duration::from_secs(2), work)
        .await
        .expect("finish the request")
        .expect("join request");
    assert!(
        matches!(answer, tool_grant::Answer::Withheld),
        "delivery must withhold a result from the old interval"
    );
    assert!(matches!(
        capability.authorized(|| panic!("the old grant must stay revoked")),
        tool_grant::Answer::Revoked
    ));
    assert_eq!(store.entries(None).expect("check committed notes"), notes);
}

#[tokio::test]
async fn a_delayed_project_query_allows_owner_transition_at_every_grant_checkpoint() {
    use std::sync::atomic::Ordering;

    for (checkpoint, writes) in [(1, true), (2, true), (2, false), (3, true)] {
        let fixture = fixture(true);
        fixture.approve_profile(false, request(true, &["memory"]));
        let (wb, project) = desktop(&fixture);
        let (bound, _, _stop) = activate(&fixture, &wb, &project);
        let store = wb.config().memory.expect("fixture memory");
        store
            .remember(
                nexus_agent_memory::Scope::Shared,
                nexus_agent_memory::Source::Person,
                "old owner note",
            )
            .expect("seed an old owner note");
        let capability = bound.test_capability();
        let (entered, paused) = tokio::sync::oneshot::channel();
        let (resume, proceed) = std::sync::mpsc::channel();
        capability.test_stall_project_check(checkpoint, move || {
            entered.send(()).expect("pause project database query");
            proceed
                .recv_timeout(Duration::from_secs(3))
                .expect("resume policy query");
        });
        let command = if writes {
            tool("remember", json!({"text": "fixture write"}))
        } else {
            tool("recall", json!({}))
        };
        let mut request = command.as_object().expect("tool call object").clone();
        request.insert("jsonrpc".into(), json!("2.0"));
        request.insert("id".into(), json!(1));
        let work = tokio::task::spawn_blocking(move || capability.answer(request));
        timeout(Duration::from_secs(2), paused)
            .await
            .expect("reach the project database query")
            .expect("pause policy query");
        {
            let mut owner = fixture
                .host
                .0
                .try_lock()
                .expect("transition can acquire owner during database I/O");
            // Sign back in as the same account. An old grant must still fail the final epoch check.
            *owner = Some(fixture.owner);
            fixture.host.3.fetch_add(1, Ordering::Release);
        }
        let requester = wb.clone();
        timeout(
            Duration::from_secs(1),
            tokio::task::spawn_blocking(move || {
                requester
                    .custom_acp_history()
                    .threads()
                    .expect("unrelated history reads");
            }),
        )
        .await
        .expect("history can acquire both guards while the grant query pauses")
        .expect("join history read");
        resume.send(()).expect("release query");
        let answer = timeout(Duration::from_secs(2), work)
            .await
            .expect("grant checks do not invert the owner and database locks")
            .expect("join grant");
        if checkpoint == 1 {
            assert!(matches!(answer, tool_grant::Answer::Revoked));
        } else {
            assert!(matches!(answer, tool_grant::Answer::Withheld));
        }
        let notes = store.entries(None).expect("read committed notes");
        let admitted = writes && checkpoint == 3;
        assert_eq!(notes.len(), if admitted { 2 } else { 1 });
        assert_eq!(notes[0].text, "old owner note");
        if admitted {
            assert_eq!(notes[1].text, "fixture write");
        }
    }
}

#[tokio::test]
async fn a_grant_releases_its_database_reservation_when_the_owner_is_busy() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let (bound, _, _stop) = activate(&fixture, &wb, &project);
    let capability = bound.test_capability();
    let (entered, paused) = tokio::sync::oneshot::channel();
    let (resume, proceed) = std::sync::mpsc::channel();
    capability.test_stall_project_check(1, move || {
        entered.send(()).expect("hold both database reservations");
        proceed
            .recv_timeout(Duration::from_secs(3))
            .expect("resume grant query");
    });
    let running = capability.clone();
    let work = tokio::task::spawn_blocking(move || {
        running.authorized(|| panic!("this grant cannot run after the owner changes"))
    });
    timeout(Duration::from_secs(2), paused)
        .await
        .expect("reach the grant reservation")
        .expect("pause grant query");

    let (held, holding) = tokio::sync::oneshot::channel();
    let host = fixture.host.clone();
    let path = fixture.store_path();
    let contender = tokio::task::spawn_blocking(move || {
        let mut owner = host.0.lock().expect("hold the owner before entering the database");
        held.send(()).expect("owner guard held");
        let db = rusqlite::Connection::open(path).expect("open fixture store");
        db.busy_timeout(Duration::from_secs(1)).expect("bound test wait");
        db.execute_batch("begin immediate; rollback")
            .expect("the grant releases its reservation while the owner is held");
        *owner = None;
    });
    holding.await.expect("wait for the owner guard");
    resume.send(()).expect("allow grant to reach the owner check");
    contender.await.expect("complete database operation");
    assert!(matches!(
        work.await.expect("complete grant"),
        tool_grant::Answer::Revoked | tool_grant::Answer::Unavailable
    ));
    assert!(matches!(
        capability.authorized(|| panic!("withdrawn grant ran")),
        tool_grant::Answer::Revoked
    ));
}

#[tokio::test]
async fn a_worktree_origin_override_returns_an_actionable_refusal() {
    use http_body_util::BodyExt;

    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let git = fixture.dir.path().join(".git");
    std::fs::create_dir(&git).expect("create fixture Git metadata");
    std::fs::write(
        git.join("config"),
        "[extensions]\nworktreeConfig = true\n[remote \"origin\"]\nurl = https://example.invalid/project\n",
    )
    .expect("set fixture origin");
    let (wb, project) = desktop(&fixture);
    let (bound, _, _stop) = activate(&fixture, &wb, &project);
    std::fs::write(
        git.join("config.worktree"),
        "[remote \"origin\"]\nurl = https://example.invalid/different\n",
    )
    .expect("add unsupported worktree override");
    let request = json!({"jsonrpc": "2.0", "method": "ping", "id": 1});
    let answer = bound
        .test_capability()
        .answer(request.as_object().expect("request object").clone());
    let response = crate::orchestra::http::local_answer(answer);
    assert_eq!(response.status(), 403);
    let body = response.into_body().collect().await.expect("read refusal").to_bytes();
    let body = String::from_utf8_lossy(&body);
    assert!(body.contains("remove identity overrides"));
    assert!(!body.contains("Try again"));
}
