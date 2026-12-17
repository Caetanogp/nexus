use super::*;

use nexus_workbench::linked::results::cut_message;

fn result_args(child: &str, seq: i64) -> Value {
    json!({"session_id":child, "turn_end_seq":seq})
}

async fn wait_batch(at: &Endpoint, child: &str) -> String {
    let wait = tool_call("wait_sessions", json!({"session_ids":[child], "timeout_s":10}));
    let response = stream_result(&post(at, &wait).await);
    assert_eq!(response["result"]["isError"], false, "{response}");
    response["result"]["content"][0]["text"]
        .as_str()
        .expect("wait text")
        .to_owned()
}

#[tokio::test]
async fn a_kept_legacy_preview_can_still_be_paged() {
    let lead = lead_with("read-legacy-result", timing(), "relay Plan the release").await;
    let s = &lead.s;
    let wb = &s.workbench;
    let prompt = format!("recall {}End", "<&".repeat(3_000));
    let expected = format!("Message 1 of this session. Heard: {prompt}");
    let child = start(s, &lead.id, SessionAgent::Claude, "Builder", &prompt).await;
    let mut answer = wb
        .wait_children(
            &lead.id,
            Wait {
                session_ids: Some(vec![child.id.clone()]),
                timeout: Duration::from_secs(10),
                mode: WaitMode::All,
            },
        )
        .await
        .expect("wait answer");
    let result = answer.results.first_mut().expect("child result");
    let seq = result.seq;
    assert_eq!(result.status, nexus_workbench::ResultStatus::Completed);
    result.last_message = cut_message(&expected);
    assert!(
        result
            .last_message
            .ends_with("[Cut here: the rest is in that session's log.]")
    );

    relay(s, &lead.id, &answer.text()).await;
    until("legacy wait confirmed and removed", || {
        !has_result(wb, &lead.id, &child.id)
    })
    .await;
    let mut args = result_args(&child.id, seq);
    let mut rebuilt = String::new();
    loop {
        let part = page(&lead.at, args.clone()).await;
        rebuilt.push_str(&part.text);
        let Some(offset) = part.next_offset else { break };
        assert_eq!(rebuilt.len(), offset);
        args["offset"] = json!(offset);
    }
    assert!(rebuilt == expected, "the pages reconstruct the original answer");

    end_relay(s, &lead.id).await;
    done(lead).await;
}

#[tokio::test]
async fn a_preview_logged_before_resume_only_offers_the_tool_conditionally() {
    for collision in [false, true] {
        let lead = lead(&format!("read-resume-{collision}")).await;
        let s = &lead.s;
        let wb = &s.workbench;
        wb.restart(&lead.id).expect("stop the original run");
        until_stopped(wb, &lead.id).await;
        let prompt = format!("recall {}", "&".repeat(40_000));
        let child = start(s, &lead.id, SessionAgent::Claude, "Builder", &prompt).await;
        let child_events = wait_for(wb, &child.id, |events| turn_ends(events).len() == 1).await;
        until("the result is pending", || has_result(wb, &lead.id, &child.id)).await;
        if collision {
            let project = wb.project(&s.project).expect("project");
            std::fs::write(
                std::path::Path::new(&project.path).join(".mcp.json"),
                r#"{"mcpServers":{"nexus_app":{"type":"http","url":"http://127.0.0.1:1/mcp"}}}"#,
            )
            .expect("fixture project MCP");
        }
        wb.send(&lead.id, "relay Check the answer")
            .await
            .expect("resume with results");
        let events = wait_for(wb, &lead.id, |events| {
            let after = turn_end_seqs(events).last().copied().unwrap_or(i64::MAX);
            events
                .iter()
                .any(|row| row.seq > after && matches!(row.event, WbEvent::Text { .. }))
        })
        .await;
        assert!(
            users(&events).iter().any(|(text, _)| {
                text.contains(&format!("[Cut here: If {READ_SESSION_RESULT} is available, use it"))
            })
        );
        let resumed = launched(s, |_| true).await;
        if collision {
            assert!(endpoint(&resumed).is_none());
            let next = start(s, &lead.id, SessionAgent::Claude, "Second builder", &prompt).await;
            let answer = wb
                .wait_children(
                    &lead.id,
                    Wait {
                        session_ids: Some(vec![next.id]),
                        timeout: Duration::from_secs(10),
                        mode: WaitMode::All,
                    },
                )
                .await
                .expect("wait answer");
            assert!(
                answer.results[0]
                    .last_message
                    .ends_with("[Cut here: the rest is in that session's log.]")
            );
        } else {
            let at = endpoint(&resumed).expect("resume granted the tools");
            assert_ne!(at.path, lead.at.path);
            let first = page(&at, result_args(&child.id, turn_end_seqs(&child_events)[0])).await;
            assert_eq!(first.text.len(), MAX_RESULT_PAGE_BYTES);
            assert!(first.next_offset.is_some());
        }
        end_relay(s, &lead.id).await;
        done(lead).await;
    }
}

#[tokio::test]
async fn an_unsupported_caller_keeps_its_crew_tools_and_its_parent_can_read_its_answer() {
    let limits = Limits {
        max_depth: Some(2),
        ..bounded()
    };
    let setup = setup_with("read-agy-child", limits, true, |config| Config {
        orchestra_timing: timing(),
        ..config
    });
    record_launches(&setup);
    let lead = lead_from(setup, "relay Plan the release").await;
    let s = &lead.s;
    {
        let mut env = s.host.extra.lock().expect("fixture environment");
        env.insert("FAKE_AGY_VERSION".into(), "1.5.24".into());
        env.insert("FAKE_AGY_RECORD_APP_ENDPOINT".into(), "1".into());
    }
    let text = "&".repeat(40_000);
    let child = start(s, &lead.id, SessionAgent::Antigravity, "Builder", &text).await;
    let events = wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 1).await;

    let record = std::fs::read_to_string(s.host.memory.join("app-endpoint")).expect("fixture endpoint");
    let record: Value = serde_json::from_str(&record).expect("endpoint JSON");
    let url = record["url"].as_str().expect("app URL");
    let token = record["headers"]
        .as_array()
        .expect("app headers")
        .iter()
        .find_map(|header| {
            (header["name"] == "Authorization").then_some(())?;
            header["value"].as_str()?.strip_prefix("Bearer ")
        })
        .expect("app token");
    let at = loopback_endpoint(url, token).expect("fixture MCP endpoint");
    let list = rpc(&post(&at, &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).await);
    let tools = list["result"]["tools"].as_array().expect("tools");
    assert!(tools.iter().any(|tool| tool["name"] == "wait_sessions"));
    assert!(tools.iter().all(|tool| tool["name"] != READ_SESSION_RESULT));
    let args = result_args(&child.id, turn_end_seqs(&events)[0]);
    let response = rpc(&post(&at, &tool_call(READ_SESSION_RESULT, args.clone())).await);
    assert_eq!(response["error"]["code"], -32602);

    assert!(
        wait_batch(&lead.at, &child.id)
            .await
            .contains(&format!("[Cut here: use {READ_SESSION_RESULT}"))
    );
    let first = page(&lead.at, args).await;
    assert!(first.text.starts_with("You said: &&"));
    assert!(first.next_offset.is_some());
    end_relay(s, &lead.id).await;
    done(lead).await;
}

#[tokio::test]
async fn an_unread_queued_cancelled_or_steered_carrier_cannot_authorize_a_page() {
    let setup = setup_timed("read-unread-carrier", timing());
    setup
        .host
        .extra
        .lock()
        .expect("fixture environment")
        .insert("FAKE_CLAUDE_NO_RESULT_BATCH_ECHO".into(), "1".into());
    let lead = lead_from(setup, "relay Plan the release").await;
    let s = &lead.s;
    let wb = &s.workbench;
    let prompt = format!("recall {}", "&".repeat(6_000));
    let child = start(s, &lead.id, SessionAgent::Claude, "Builder", &prompt).await;
    let child_events = wait_for(wb, &child.id, |events| turn_ends(events).len() == 1).await;
    let args = result_args(&child.id, turn_end_seqs(&child_events)[0]);
    for (phrase, steer) in [("Cancel this", false), ("Steer this", true)] {
        wb.queue(&lead.id, phrase).await.expect("queue the parent prompt");
        let log = wb.events(&lead.id, 0).expect("parent events");
        let row = log
            .iter()
            .find(|row| matches!(&row.event, WbEvent::User {text, ..} if text == phrase))
            .expect("queued message");
        assert!(
            users(&log)
                .iter()
                .any(|(text, _)| text.contains(&format!("[Cut here: use {READ_SESSION_RESULT}")))
        );
        assert_eq!(refusal(&lead.at, args.clone()).await["code"], "bad_input");
        if steer {
            wb.queue_steer(&lead.id, row.seq).expect("steer the queued message");
        } else {
            wb.queue_cancel(&lead.id, row.seq).expect("cancel the queued message");
        }
        assert_eq!(refusal(&lead.at, args.clone()).await["code"], "bad_input");
    }
    end_relay(s, &lead.id).await;
    done(lead).await;
}
