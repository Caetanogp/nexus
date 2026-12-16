use super::*;

#[tokio::test]
async fn bearer_is_removed_from_live_and_reopened_text_nested_data_and_errors() {
    let fixture = fixture(true);
    fixture.approve_profile(true, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let mut process = launch(&fixture, &wb, &project);
    ready(&mut process).await;
    let mut note = tool("remember", json!({}));
    note["includeBearerInNote"] = json!(true);
    memory_result(&call(&fixture, &mut process, note).await);
    let store = wb.config().memory.expect("fixture memory store");
    let notes = store.entries_with_issues(None).expect("read fake memory store").entries;
    assert!(notes.iter().any(|entry| entry.text == "Bearer note [redacted]"));
    assert!(!notes.iter().any(|entry| entry.text.contains("nexus-acp-")));
    process
        .prompt("echo-grant".into())
        .expect("ask offline peer to echo the bearer");
    let first = event(&mut process, |event| matches!(event, LocalEvent::Delta { .. })).await;
    assert!(matches!(first, LocalEvent::Delta { text, .. } if text == "Begin "));
    let second = event(&mut process, |event| matches!(event, LocalEvent::Delta { .. })).await;
    assert!(matches!(second, LocalEvent::Delta { text, .. } if text == "Begin [redacted] end"));
    let detail = event(&mut process, |event| {
        matches!(
            event,
            LocalEvent::Recorded {
                event: WbEvent::Tool { .. },
                ..
            }
        )
    })
    .await;
    assert!(format!("{detail:?}").contains("[redacted]"));
    turn(&mut process, TurnStatus::Error).await;
    let id = process.id().to_owned();
    process.stop().await.expect("stop the peer");
    drop(wb);
    let reopened = fixture.workbench();
    let history = format!(
        "{:?}",
        reopened.custom_acp_history().events(&id).expect("reopen saved history")
    );
    assert!(history.contains("Begin [redacted] end"));
    assert!(history.contains("Synthetic denial [redacted]"));
    assert!(history.contains("nested") && !history.contains("nexus-acp-"));
}

#[tokio::test]
async fn split_bearer_is_redacted_across_drain_after_pipe_closure_or_child_exit() {
    for order in ["stdin", "stdout", "exit"] {
        let fixture = fixture(true);
        fixture.approve_profile(false, request(true, &["memory"]));
        let (wb, project) = desktop(&fixture);
        let mut process = launch(&fixture, &wb, &project);
        ready(&mut process).await;
        process
            .prompt(format!("drain-grant-{order}"))
            .expect("ask the fake peer to split the bearer");
        let first = event(&mut process, |event| matches!(event, LocalEvent::Delta { .. })).await;
        assert!(matches!(first, LocalEvent::Delta { text, .. } if text == "Begin "));
        std::fs::write(fixture.dir.path().join("release-output"), "").expect("let the peer close its pipe");
        if order == "exit" {
            wait_for_peer_exit(&fixture);
        }
        let end = timeout(Duration::from_secs(5), process.wait())
            .await
            .expect("finish the drain");
        assert_eq!(end.is_ok(), order != "stdout");
        if order != "exit" {
            assert!(fixture.trace().iter().any(|row| row["grant_revoked"] == order));
        }

        let events = wb
            .custom_acp_history()
            .events(process.id())
            .expect("read drained history");
        let texts = events
            .iter()
            .filter_map(|row| match &row.body {
                CustomEventBody::Event(event) => match event.as_ref() {
                    WbEvent::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                },
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(texts, ["Begin [redacted] end"], "{order}");
        assert!(matches!(
            events.last().map(|row| &row.body),
            Some(CustomEventBody::Event(event)) if matches!(event.as_ref(), WbEvent::TurnEnd { status, .. }
                if *status == if order == "stdout" { TurnStatus::Interrupted } else { TurnStatus::Completed })
        ));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn withdrawal_during_grant_launch_rejects_same_owner_reentry() {
    for at_spawn in [false, true] {
        let fixture = Arc::new(fixture(true));
        fixture.approve_profile(false, request(true, &["memory"]));
        let (wb, project) = desktop(&fixture);
        let (entered, release) = if at_spawn {
            // Selection, planning and the history claim precede the final spawn check.
            fixture.pause_owner_check(3)
        } else {
            Fixture::pause_gate(&fixture.host.4, 0)
        };
        let start = {
            let (fixture, wb) = (fixture.clone(), wb.clone());
            tokio::task::spawn_blocking(move || fixture.fresh_for_project(&wb, &project))
        };
        timeout(Duration::from_secs(3), entered)
            .await
            .expect("reach the blocked launch")
            .expect("observe the launch checkpoint");
        {
            let mut owner = fixture.host.0.try_lock().expect("withdraw the owner");
            *owner = None;
            wb.request_stop_local_acp();
            fixture.host.3.fetch_add(1, std::sync::atomic::Ordering::Release);
            *owner = Some(fixture.owner);
        }
        let history = wb.custom_acp_history();
        if !at_spawn {
            assert!(
                history
                    .threads()
                    .expect("read history while preparation waits")
                    .is_empty()
            );
        }
        release.send(()).expect("release the launch");
        assert!(start.await.expect("join the launch").is_err());
        let threads = history.threads().expect("read history after rejection");
        if at_spawn {
            let [thread] = threads.as_slice() else {
                panic!("expected one failed launch claim")
            };
            assert!(thread.native_id.is_none());
            history
                .delete(&thread.id)
                .expect("the failed launch released its claim");
        } else {
            assert!(threads.is_empty());
        }
        assert!(fixture.trace().is_empty());
    }
}

#[tokio::test]
async fn bearer_fragments_across_thoughts_and_tool_updates_never_reach_events() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let mut process = launch(&fixture, &wb, &project);
    ready(&mut process).await;
    for prompt in ["cross-prefix", "cross-private"] {
        process
            .prompt(prompt.into())
            .expect("ask the fake peer to split the bearer");
        let first = event(&mut process, |event| matches!(event, LocalEvent::Delta { .. })).await;
        assert!(matches!(first, LocalEvent::Delta { text, .. } if text == "Begin "));
        let thought = event(&mut process, |event| {
            matches!(
                event,
                LocalEvent::Recorded {
                    event: WbEvent::Thinking { .. },
                    ..
                }
            )
        })
        .await;
        assert!(
            matches!(thought, LocalEvent::Recorded { event: WbEvent::Thinking { text, .. }, .. } if text == "[redacted] end")
        );
        turn(&mut process, TurnStatus::Completed).await;
    }
    let id = process.id().to_owned();
    process.stop().await.expect("stop the peer");
    drop(wb);
    let reopened = fixture.workbench();
    let events = reopened.custom_acp_history().events(&id).expect("reopen saved history");
    let thoughts = events
        .iter()
        .filter_map(|event| match &event.body {
            CustomEventBody::Event(event) => match &**event {
                WbEvent::Thinking { text, .. } => Some(text.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(thoughts == ["[redacted] end", "[redacted] end"]);
}

#[tokio::test]
async fn turn_boundaries_preserve_plain_prefixes_and_flush_private_fragments() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let mut process = launch(&fixture, &wb, &project);
    ready(&mut process).await;
    for (prompt, expected) in [
        ("boundary-prefix", "nexus-acp-"),
        ("boundary-private", "[redacted]"),
        ("boundary-ordinary", "ordinary next turn"),
    ] {
        process
            .prompt(prompt.into())
            .expect("ask the fake peer for a partial frame");
        let recorded = event(&mut process, |event| {
            matches!(
                event,
                LocalEvent::Recorded {
                    event: WbEvent::Text { .. },
                    ..
                }
            )
        })
        .await;
        assert!(matches!(recorded, LocalEvent::Recorded { event: WbEvent::Text { text, .. }, .. } if text == expected));
        turn(&mut process, TurnStatus::Completed).await;
    }
    let id = process.id().to_owned();
    process.stop().await.expect("stop peer");
    drop(wb);
    let reopened = fixture.workbench();
    let events = reopened.custom_acp_history().events(&id).expect("reopen saved history");
    let texts = events
        .iter()
        .filter_map(|event| match &event.body {
            CustomEventBody::Event(event) => match &**event {
                WbEvent::Text { text, .. } => Some(text.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(texts == ["nexus-acp-", "[redacted]", "ordinary next turn"]);
}

#[tokio::test]
async fn registration_lookup_releases_history_and_owner_and_rejects_changed_snapshots() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let history = wb.custom_acp_history();
    let mut profiles = fixture.registry();
    let selection = history
        .select(SessionIdentity::Acp(fixture.id), &mut profiles)
        .expect("select profile");
    let start = history.prepare(selection, &mut profiles).expect("prepare profile");
    let nested = fixture.dir.path().join("nested");
    std::fs::create_dir(&nested).expect("create nested cwd");
    let (_stop, stopping) = watch::channel(false);
    let tool_grant::Setup::Granted { pending, .. } =
        tool_grant::Pending::prepare(&wb, &start, &project, &nested, stopping)
            .expect("prepare the only registered project")
    else {
        panic!("pending grant");
    };
    let (bound, _) = pending.activate().expect("activate fixture grant");
    let capability = bound.test_capability();
    for withdraw in [false, true] {
        let capability = capability.clone();
        let (entered, running) = tokio::sync::oneshot::channel();
        let (resume, finish) = std::sync::mpsc::channel();
        let lookup = tokio::task::spawn_blocking(move || {
            capability.test_stalled_path_lookup(|| {
                entered.send(()).expect("snapshot captured");
                finish
                    .recv_timeout(Duration::from_secs(3))
                    .expect("finish the path lookup");
            })
        });
        running.await.expect("wait for the stalled fixture");
        let requester = wb.clone();
        let new_root = nested.clone();
        timeout(
            Duration::from_secs(1),
            tokio::task::spawn_blocking(move || {
                requester
                    .custom_acp_history()
                    .threads()
                    .expect("history can progress during lookup");
                if !withdraw {
                    let added = requester
                        .store()
                        .add_project(&new_root, 1)
                        .expect("register nested project during lookup");
                    requester
                        .set_memory_sharing(&added.id, Sharing::Off)
                        .expect("disable new project memory");
                }
            }),
        )
        .await
        .expect("lookup must not hold shared guards")
        .expect("join project registration");
        if withdraw {
            *fixture.host.0.try_lock().expect("withdrawal can acquire owner lock") = None;
        }
        resume.send(()).expect("finish lookup");
        let answer = lookup.await.expect("join lookup");
        if withdraw {
            assert!(matches!(answer, tool_grant::Answer::Revoked));
        } else {
            assert!(matches!(answer, tool_grant::Answer::Unavailable));
        }
    }
}

#[tokio::test]
async fn two_live_profiles_in_one_registry_cannot_exchange_bearers() {
    let first = fixture(true);
    first.approve_profile(false, request(true, &["memory"]));
    let mut second = fixture(true);
    second.owner = first.owner;
    second.approvals = first.approvals.clone();
    second.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&first);
    let other = wb
        .store()
        .add_project(second.dir.path(), 1)
        .expect("register the second fixture project");
    let mut one = launch(&first, &wb, &project);
    let mut two = launch(&second, &wb, &other.id);
    tokio::join!(ready(&mut one), ready(&mut two));
    let (cross_one, cross_two) = tokio::join!(
        call(
            &first,
            &mut one,
            json!({"method": "tools/list", "endpoint": endpoint(&second)})
        ),
        call(
            &second,
            &mut two,
            json!({"method": "tools/list", "endpoint": endpoint(&first)})
        ),
    );
    assert_eq!(cross_one["status"], 401);
    assert_eq!(cross_two["status"], 401);
    let mut notification = tool("remember", json!({"text": "a notification must not write"}));
    notification["notification"] = json!(true);
    assert_eq!(call(&first, &mut one, notification).await["status"], 202);
    let result = memory_result(&call(&first, &mut one, tool("recall", json!({}))).await);
    assert!(!result.to_string().contains("a notification must not write"));

    let mut registry = first.registry();
    registry
        .edit(first.id, first.owner, first.profile(false, request(false, &["memory"])))
        .expect("disable the first profile in the shared registry");
    let denied = call(&first, &mut one, tool("recall", json!({}))).await;
    assert_eq!(denied["status"], 401);
    memory_result(&call(&second, &mut two, tool("recall", json!({}))).await);
    one.stop().await.expect("stop first peer");
    two.stop().await.expect("stop second peer");
}

#[tokio::test]
async fn contention_rejects_the_call_without_blocking_or_revoking_its_grant() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let mut process = launch(&fixture, &wb, &project);
    ready(&mut process).await;

    let approvals = rusqlite::Connection::open(&fixture.approvals).expect("open fake registry");
    approvals
        .execute_batch("begin immediate")
        .expect("hold the SQLite writer lock");
    let blocked = timeout(
        Duration::from_secs(2),
        call(&fixture, &mut process, tool("recall", json!({}))),
    )
    .await
    .expect("registry contention must return without waiting for its lock");
    assert_eq!(blocked["status"], 503);
    approvals.execute_batch("rollback").expect("release the registry lock");

    let root = wb.config().memory.expect("fake memory store").root().to_owned();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(root.join("lock"))
        .expect("open the memory lock");
    lock.lock().expect("hold the memory writer lock");
    let blocked = timeout(
        Duration::from_secs(2),
        call(&fixture, &mut process, tool("remember", json!({"text": "blocked"}))),
    )
    .await
    .expect("memory contention must return without waiting for its lock");
    assert_eq!(blocked["body"]["result"]["isError"], true);
    assert!(blocked.to_string().contains("Shared memory is busy"));
    drop(lock);
    let result = memory_result(&call(&fixture, &mut process, tool("recall", json!({}))).await);
    assert!(!result.to_string().contains("blocked"));
    process.stop().await.expect("stop peer");
}

#[tokio::test]
async fn a_slow_memory_call_releases_owner_and_history_and_withholds_results_after_signout() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let history = wb.custom_acp_history();
    let mut registry = fixture.registry();
    let selection = history
        .select(SessionIdentity::Acp(fixture.id), &mut registry)
        .expect("select the fixture profile");
    let start = history
        .prepare(selection, &mut registry)
        .expect("prepare the offline profile");
    let run = history
        .record_start(&start, &project, "Offline")
        .expect("record the fixture run");
    let (_stop, stopping) = watch::channel(false);
    let tool_grant::Setup::Granted { pending: grant, .. } =
        tool_grant::Pending::prepare(&wb, &start, &project, fixture.dir.path(), stopping)
            .expect("prepare in the registered project")
    else {
        panic!("pending memory grant");
    };
    let (bound, _) = grant.activate().expect("activate a fixture grant");
    let capability = bound.test_capability();
    let (entered, running) = tokio::sync::oneshot::channel();
    let (resume, finish) = std::sync::mpsc::channel();
    let work = tokio::task::spawn_blocking(move || {
        capability.authorized(|| {
            entered.send(()).expect("slow memory fixture entered");
            finish
                .recv_timeout(Duration::from_secs(3))
                .expect("finish the slow memory operation");
            tool_grant::Answer::Rpc(json!({"data": "synthetic owner data"}))
        })
    });
    running.await.expect("wait for the slow call to start");
    let requester = wb.clone();
    timeout(
        Duration::from_secs(1),
        tokio::task::spawn_blocking(move || {
            requester
                .custom_acp_history()
                .threads()
                .expect("read history while memory is running");
        }),
    )
    .await
    .expect("unrelated history can acquire both guards")
    .expect("join history read");
    *fixture.host.0.try_lock().expect("signout can acquire owner lock") = None;
    resume.send(()).expect("let the already admitted operation finish");
    assert!(matches!(
        work.await.expect("join memory call"),
        tool_grant::Answer::Withheld
    ));
    history.finish(&run).expect("release the old fixture claim");
}

#[tokio::test]
async fn drained_initialize_after_child_exit_cannot_activate_a_pending_grant() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let history = wb.custom_acp_history();
    let mut registry = fixture.registry();
    let selection = history
        .select(SessionIdentity::Acp(fixture.id), &mut registry)
        .expect("select the fixture profile");
    let start = history
        .prepare(selection, &mut registry)
        .expect("prepare the offline profile");
    let run = history
        .record_start(&start, &project, "Offline")
        .expect("record the fixture run");
    let (_stop, stopping) = watch::channel(false);
    let setup = tool_grant::Pending::prepare(&wb, &start, &project, fixture.dir.path(), stopping)
        .expect("prepare in the registered project");
    let tool_grant::Setup::Granted { pending: grant, .. } = setup else {
        panic!("expected pending memory grant");
    };
    let mut driver = local_driver(&start, fixture.dir.path()).expect("build local driver");
    driver.local_tools(grant);
    let outbound = driver.open();
    let [Out::Reply(request)] = outbound.as_slice() else {
        panic!("expected initialize request");
    };
    let request: Value = serde_json::from_str(request).expect("decode initialize request");
    driver.revoke_local_tools();
    let buffered = json!({"jsonrpc": "2.0", "id": request["id"], "result": {
        "protocolVersion": 1, "agentCapabilities": {"mcpCapabilities": {"http": true}},
    }});
    let output = driver.read(&buffered.to_string());
    assert!(!output.iter().any(|event| matches!(event, Out::Reply(_))));
    assert!(output.iter().any(|event| matches!(event, Out::Close)));
    history.fail_start(&run).expect("release the fixture claim");
}

#[tokio::test]
async fn partial_bearer_echo_is_taken_once_and_cannot_carry_into_the_next_prompt() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let history = wb.custom_acp_history();
    let mut registry = fixture.registry();
    let selection = history
        .select(SessionIdentity::Acp(fixture.id), &mut registry)
        .expect("select the fixture profile");
    let start = history.prepare(selection, &mut registry).expect("prepare the fixture");
    let (_stop, stopping) = watch::channel(false);
    let tool_grant::Setup::Granted { pending, .. } =
        tool_grant::Pending::prepare(&wb, &start, &project, fixture.dir.path(), stopping).expect("prepare the grant")
    else {
        panic!("expected pending tools");
    };
    let mut driver = local_driver(&start, fixture.dir.path()).expect("build the fixture driver");
    driver.local_tools(pending);
    let request = |out: Vec<Out>| {
        out.into_iter()
            .find_map(|event| match event {
                Out::Reply(line) => Some(serde_json::from_str::<Value>(&line).expect("decode ACP request")),
                _ => None,
            })
            .expect("driver sent an ACP request")
    };
    let response = |id: &Value, result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string();
    let initialize = request(driver.open());
    let new = request(driver.read(&response(
        &initialize["id"],
        json!({
            "protocolVersion": 1, "agentCapabilities": {"mcpCapabilities": {"http": true}},
        }),
    )));
    let headers = new
        .pointer("/params/mcpServers/0/headers")
        .and_then(Value::as_array)
        .expect("ACP auth headers");
    let bearer = headers
        .iter()
        .find(|header| {
            header["name"]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case("authorization"))
        })
        .and_then(|header| header["value"].as_str())
        .and_then(|value| value.strip_prefix("Bearer "))
        .expect("fixture bearer");
    driver.read(&response(&new["id"], json!({"sessionId": "offline"})));

    let send = |driver: &mut acp::Driver, text: &str| {
        request(driver.say(Say::User {
            text: text.into(),
            images: Vec::new(),
        }))
    };
    let update = |kind: &str, text: &str| {
        json!({
            "jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": "offline", "update": {"sessionUpdate": kind, "content": {"type": "text", "text": text}},
            },
        })
        .to_string()
    };
    let first = send(&mut driver, "first prompt");
    let first_fragment = format!("literal {}", &bearer[..bearer.len() / 2]);
    assert!(driver.read(&update("user_message_chunk", &first_fragment)).is_empty());
    let acted = driver.read(&update("agent_message_chunk", "response"));
    assert!(
        acted
            .iter()
            .any(|event| matches!(event, Out::Taken { texts } if texts == &["literal [redacted]"]))
    );
    assert!(
        driver
            .read(&update("user_message_chunk", &bearer[bearer.len() / 2..]))
            .is_empty()
    );
    let ended = driver.read(&response(&first["id"], json!({"stopReason": "end_turn"})));
    assert!(!ended.iter().any(|event| matches!(event, Out::Taken { .. })));
    let second = send(&mut driver, "second prompt");
    let ended = driver.read(&response(&second["id"], json!({"stopReason": "end_turn"})));
    let taken = ended
        .iter()
        .filter_map(|event| match event {
            Out::Taken { texts } => Some(texts.as_slice()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(taken, [&["second prompt"]]);
}
