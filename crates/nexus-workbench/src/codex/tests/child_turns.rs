use super::*;

fn fixture() -> Driver {
    let mut driver = codex(false);
    running(&mut driver);
    lines(
        &mut driver,
        &[json!({"method":"item/started","params":{"threadId":"thr_1","item":{
            "type":"subAgentActivity","id":"call","kind":"started","agentThreadId":"child","agentPath":"/root/scan"
        }}})],
    );
    driver
}

fn child(driver: &mut Driver, method: &str, mut params: Value) -> Vec<Out> {
    params["threadId"] = json!("child");
    lines(driver, &[json!({"method":method,"params":params})])
}

fn start(driver: &mut Driver, id: &str) -> Vec<Out> {
    child(driver, "turn/started", json!({"turn":{"id":id}}))
}

fn complete(driver: &mut Driver, id: &str) -> Vec<Out> {
    child(
        driver,
        "turn/completed",
        json!({"turn":{"id":id,"status":"interrupted"}}),
    )
}

fn stop(driver: &mut Driver) -> Vec<Out> {
    driver.say(Say::TaskStop {
        request: "stop".into(),
        task_id: "child".into(),
    })
}

fn parent_activity(driver: &mut Driver) -> Vec<Out> {
    lines(
        driver,
        &[json!({"method":"item/completed","params":{"threadId":"thr_1","item":{
            "type":"subAgentActivity","id":"activity","kind":"completed","agentThreadId":"child"
        }}})],
    )
}

fn parent_wait(driver: &mut Driver) -> Vec<Out> {
    lines(
        driver,
        &[json!({"method":"item/completed","params":{"threadId":"thr_1","item":{
            "type":"collabAgentToolCall","id":"wait","tool":"wait","agentsStates":{
                "child":{"status":"completed","message":"Old summary"}
            }
        }}})],
    )
}

#[test]
fn stale_starts_and_terminal_reports_leave_the_successor_stoppable() {
    let prior_reports: [fn(&mut Driver) -> Vec<Out>; 3] =
        [parent_activity, parent_wait, |driver| complete(driver, "A")];
    for prior_report in prior_reports {
        let mut driver = fixture();
        assert_eq!(start(&mut driver, "A"), [Out::TaskReady("child".into())]);
        assert!(!prior_report(&mut driver).is_empty());
        assert!(matches!(
            stop(&mut driver).as_slice(),
            [Out::Answered { result: Err(_), .. }]
        ));
        assert!(start(&mut driver, "B").contains(&Out::TaskReady("child".into())));
        assert!(start(&mut driver, "B").is_empty());
        assert!(start(&mut driver, "A").is_empty());
        assert!(complete(&mut driver, "A").is_empty());
        assert!(parent_activity(&mut driver).is_empty());
        assert!(parent_wait(&mut driver).is_empty());

        let sent = written(&stop(&mut driver));
        assert_eq!(sent[0]["method"], "turn/interrupt");
        assert_eq!(sent[0]["params"], json!({"threadId":"child","turnId":"B"}));

        let end = complete(&mut driver, "B");
        assert!(end.iter().any(|out| matches!(out,
            Out::Event(WbEvent::Task { status: TaskStatus::Stopped, description, .. })
            if description.is_empty()
        )));
        assert!(complete(&mut driver, "B").is_empty());
        assert!(start(&mut driver, "B").is_empty());
    }
}

#[test]
fn replacing_a_discovered_turn_ignores_its_items_and_stale_parent_reports() {
    let mut driver = fixture();
    let delta = |turn: &str| json!({"turnId":turn,"itemId":"answer","delta":"Child"});
    assert!(child(&mut driver, "item/agentMessage/delta", delta("A")).contains(&Out::TaskReady("child".into())));
    assert_eq!(start(&mut driver, "B"), [Out::TaskReady("child".into())]);
    assert!(parent_activity(&mut driver).is_empty());
    assert!(complete(&mut driver, "A").is_empty());
    assert!(child(&mut driver, "item/agentMessage/delta", delta("A")).is_empty());
    assert!(matches!(
        child(&mut driver, "item/agentMessage/delta", json!({"turnId":"B","itemId":"fresh","delta":"Current"})).as_slice(),
        [Out::Delta { text, .. }] if text == "Current"
    ));
}

#[test]
fn a_late_child_message_still_reaches_its_agent_call() {
    for known_turn in [false, true] {
        let mut driver = fixture();
        if known_turn {
            start(&mut driver, "A");
        }
        assert!(!parent_activity(&mut driver).is_empty());
        if known_turn {
            assert!(complete(&mut driver, "A").is_empty());
        }

        for (id, turn) in [("scoped", Some("A")), ("unscoped", None)] {
            let mut params = json!({"item":{"type":"agentMessage","id":id,"text":"Late answer"}});
            if let Some(turn) = turn {
                params["turnId"] = json!(turn);
            }
            assert!(matches!(
                child(&mut driver, "item/completed", params).as_slice(),
                [Out::Event(WbEvent::Text { parent: Some(parent), text, .. })]
                    if parent == "call" && text == "Late answer"
            ));
        }
        assert!(start(&mut driver, "A").is_empty());
    }
}
