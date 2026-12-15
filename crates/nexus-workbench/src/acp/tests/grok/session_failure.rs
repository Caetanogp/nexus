use super::*;

fn bind_error(session_id: &str) -> String {
    format!("workspace session not found: {session_id} — call bind_local_session() first")
}

fn opened_driver() -> Driver {
    let (mut driver, open) = open(Default, false);
    let id = answer_open(&mut driver, &open["id"], Default);
    driver.read(&reply(&id, None));
    driver
}

fn active_turn() -> (Driver, Value) {
    let mut driver = opened_driver();
    let out = driver.prompt("Read the file".into(), vec![]);
    assert_eq!(methods(&out), ["session/prompt"]);
    (driver, sent(&out)[0]["id"].clone())
}

fn tool_update(driver: &mut Driver, call: &str, fields: Value) -> Vec<Out> {
    let mut update = fields;
    update["sessionUpdate"] = json!("tool_call_update");
    update["toolCallId"] = json!(call);
    update["title"] = json!("read_file");
    driver.read(
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {"sessionId": SESSION, "update": update},
        })
        .to_string(),
    )
}

fn tool_error(message: &str) -> Value {
    json!({"error": "tool_execution_failed", "message": message})
}

fn failed_tool(driver: &mut Driver, call: &str, message: &str) -> Vec<Out> {
    tool_update(
        driver,
        call,
        json!({"status": "failed", "rawOutput": tool_error(message)}),
    )
}

fn permission_request(driver: &mut Driver, call: &str) -> Vec<Out> {
    driver.read(
        &json!({
            "jsonrpc": "2.0",
            "id": call,
            "method": "session/request_permission",
            "params": {
                "sessionId": SESSION,
                "toolCall": {"toolCallId": call, "kind": "read", "status": "pending"},
                "options": [{"kind": "allow_once", "optionId": "once"}],
            },
        })
        .to_string(),
    )
}

fn answer_prompt(driver: &mut Driver, prompt: &Value, stop: &str) -> Vec<Out> {
    driver.read(&json!({"jsonrpc": "2.0", "id": prompt, "result": {"stopReason": stop}}).to_string())
}

fn assert_failed_with(out: &[Out], notice: &str) {
    assert!(
        out.iter().any(|entry| matches!(
            entry,
            Out::Result { error: Some(error), interrupted: false, .. } if error == notice
        )),
        "{out:?}"
    );
}

#[test]
fn grok_bind_error_cancels_the_turn_and_notices_once() {
    let (mut driver, prompt) = active_turn();
    let temp = std::env::temp_dir().join(format!("wb-grok-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&temp).expect("create the test temporary directory");
    driver.agent_temp_dir(temp.clone());

    let error = bind_error(SESSION);
    let first = failed_tool(&mut driver, "first", &error);
    let first_notices = notices(&first);
    assert_eq!(first_notices.len(), 1, "{first:?}");
    assert!(first_notices[0].contains(&temp.display().to_string()));
    #[cfg(unix)]
    assert!(
        first_notices[0]
            .lines()
            .nth(1)
            .is_some_and(|reading| reading.ends_with(" free")),
        "{first_notices:?}"
    );
    assert_eq!(methods(&first), ["session/cancel"]);
    assert_eq!(sent(&first)[0]["params"]["sessionId"], SESSION);

    let second = failed_tool(&mut driver, "second", &error);
    assert!(notices(&second).is_empty(), "{second:?}");
    assert!(sent(&second).is_empty(), "{second:?}");

    let queued = driver.say(Say::User {
        text: "Try again".into(),
        images: vec![],
    });
    assert_eq!(queued, [Out::TurnQueued(crate::driver::QueuedTurn::DriverInput(None))]);
    let finished = answer_prompt(&mut driver, &prompt, "cancelled");
    assert_failed_with(&finished, &first_notices[0]);
    assert_eq!(methods(&finished), ["session/prompt"]);
    let next_prompt = &sent(&finished)[0];
    assert_eq!(next_prompt["params"]["prompt"][0]["text"], "Try again");

    let next = failed_tool(&mut driver, "third", &error);
    std::fs::remove_dir(&temp).expect("remove the test temporary directory");
    let next_notices = notices(&next);
    assert_eq!(next_notices.len(), 1, "{next:?}");
    assert_eq!(methods(&next), ["session/cancel"]);
    assert_failed_with(
        &answer_prompt(&mut driver, &next_prompt["id"], "cancelled"),
        &next_notices[0],
    );
}

#[test]
fn grok_bind_error_fails_an_agent_initiated_turn_when_it_goes_quiet() {
    let mut driver = opened_driver();
    let out = failed_tool(&mut driver, "first", &bind_error(SESSION));
    assert_eq!(methods(&out), ["session/cancel"]);
    let notices = notices(&out);
    assert_eq!(notices.len(), 1, "{out:?}");
    assert_failed_with(&driver.quiet(), &notices[0]);
}

#[test]
fn grok_ordinary_tool_error_keeps_the_turn_running() {
    let (mut driver, _) = active_turn();
    for (call, message) in [
        ("first", "File not found".to_string()),
        ("second", bind_error("a-different-session")),
    ] {
        let out = failed_tool(&mut driver, call, &message);
        assert!(notices(&out).is_empty(), "{out:?}");
        assert!(sent(&out).is_empty(), "{out:?}");
    }
}

#[test]
fn grok_cancels_pending_and_late_approvals_after_bind_failure() {
    let mut driver = opened_driver();
    let pending = permission_request(&mut driver, "pending");
    assert!(
        pending
            .iter()
            .any(|out| matches!(out, Out::Event(WbEvent::Approval { .. })))
    );

    tool_update(&mut driver, "late", json!({"kind": "read", "status": "pending"}));
    let failed = failed_tool(&mut driver, "failed", &bind_error(SESSION));
    assert!(
        sent(&failed)
            .iter()
            .any(|reply| { reply["id"] == "pending" && reply["result"]["outcome"]["outcome"] == "cancelled" })
    );

    let late = permission_request(&mut driver, "late");
    assert_eq!(
        sent(&late),
        [json!({"jsonrpc": "2.0", "id": "late", "result": {"outcome": {"outcome": "cancelled"}}})]
    );
    assert_eq!(late.len(), 1, "{late:?}");
    assert!(driver.asking.is_empty(), "{late:?}");
    assert!(driver.quiet_after().is_some());
    assert_failed_with(&driver.quiet(), &notices(&failed)[0]);
}

#[test]
fn grok_normal_end_turn_still_reports_the_bind_failure() {
    let (mut driver, prompt) = active_turn();
    let failed = failed_tool(&mut driver, "failed", &bind_error(SESSION));
    let notices = notices(&failed);
    assert_eq!(notices.len(), 1, "{failed:?}");
    assert_failed_with(&answer_prompt(&mut driver, &prompt, "end_turn"), &notices[0]);
}

#[test]
fn grok_waits_for_failed_status_and_checks_stored_output() {
    let (mut driver, _) = active_turn();
    let raw = tool_error(&bind_error(SESSION));
    let completed = tool_update(
        &mut driver,
        "completed",
        json!({"status": "completed", "rawOutput": raw}),
    );
    assert!(notices(&completed).is_empty(), "{completed:?}");
    assert!(sent(&completed).is_empty(), "{completed:?}");

    let running = tool_update(&mut driver, "split", json!({"status": "in_progress", "rawOutput": raw}));
    assert!(notices(&running).is_empty(), "{running:?}");
    assert!(sent(&running).is_empty(), "{running:?}");
    let failed = tool_update(&mut driver, "split", json!({"status": "failed"}));
    assert_eq!(notices(&failed).len(), 1, "{failed:?}");
    assert_eq!(methods(&failed), ["session/cancel"]);
}
