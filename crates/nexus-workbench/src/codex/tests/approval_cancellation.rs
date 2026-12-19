use super::{Background, Driver, Out, Protocol, Say, Value, codex, json, lines, running};

const LEAD: &str = "thr_1";
const WAITING: &str = "waiting";
const RUNNING: &str = "running";
const SHARED: &str = "shared-command";

fn driver_with_children(threads: &[&str]) -> Driver {
    let mut driver = codex(false);
    running(&mut driver);
    lines(
        &mut driver,
        &[json!({"method":"turn/started","params":{"threadId":LEAD,"turn":{"id":"lead-turn"}}})],
    );
    for thread in threads {
        lines(
            &mut driver,
            &[json!({"method":"item/started","params":{"threadId":LEAD,"item":{
                "type":"subAgentActivity","id":format!("{thread}-call"),"kind":"started",
                "agentThreadId":thread,"agentPath":format!("/root/{thread}")
            }}})],
        );
    }
    driver
}

fn command(method: &str, thread: &str, item: &str) -> Value {
    json!({"method":method,"params":{"threadId":thread,"item":{
        "id":item,"type":"commandExecution","command":"pwd","status":"completed"
    }}})
}

fn approval(method: &str, id: u64, thread: &str, item: &str) -> Value {
    json!({"id":id,"method":method,"params":{"threadId":thread,"itemId":item,"command":"pwd"}})
}

fn command_approval(id: u64, thread: &str, item: &str) -> Value {
    approval("item/commandExecution/requestApproval", id, thread, item)
}

fn resolved(id: u64) -> Value {
    json!({"method":"serverRequest/resolved","params":{"requestId":id}})
}

fn child_end(thread: &str) -> Value {
    json!({"method":"turn/completed","params":{
        "threadId":thread,"turn":{"id":"child-turn","status":"interrupted"}
    }})
}

fn drained(out: &[Out]) -> Vec<&str> {
    out.iter()
        .filter_map(|event| match event {
            Out::Background(Background::Ended(thread)) => Some(thread.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn an_approval_can_only_drain_the_child_that_asked() {
    let mut driver = driver_with_children(&[WAITING, RUNNING]);
    lines(
        &mut driver,
        &[
            command("item/started", WAITING, SHARED),
            command("item/started", RUNNING, SHARED),
            command_approval(41, LEAD, SHARED),
            command_approval(42, WAITING, SHARED),
        ],
    );

    assert!(drained(&lines(&mut driver, &[child_end(RUNNING)])).is_empty());
    assert_eq!(drained(&lines(&mut driver, &[child_end(WAITING)])), [WAITING]);

    for id in [41, 42] {
        assert_eq!(
            lines(&mut driver, &[resolved(id)]),
            [Out::Cancelled {
                request_id: format!("{SHARED}#{id}")
            }]
        );
    }
    assert!(lines(&mut driver, &[resolved(42)]).is_empty());
    assert!(
        driver
            .say(Say::Deny {
                request_id: format!("{SHARED}#42"),
                message: Some("Use another command".into()),
            })
            .is_empty()
    );
    assert_eq!(
        drained(&lines(&mut driver, &[command("item/completed", RUNNING, SHARED)])),
        [RUNNING]
    );
}

#[test]
fn a_file_approval_with_the_same_id_does_not_drain_a_command() {
    let mut driver = driver_with_children(&[RUNNING]);
    lines(
        &mut driver,
        &[
            command("item/started", RUNNING, SHARED),
            approval("item/fileChange/requestApproval", 41, RUNNING, SHARED),
        ],
    );
    assert!(drained(&lines(&mut driver, &[child_end(RUNNING)])).is_empty());
    assert_eq!(
        lines(&mut driver, &[resolved(41)]),
        [Out::Cancelled {
            request_id: format!("{SHARED}#41")
        }]
    );
    assert_eq!(
        drained(&lines(&mut driver, &[command("item/completed", RUNNING, SHARED)])),
        [RUNNING]
    );
}

#[test]
fn withdrawing_a_command_approval_drains_the_exact_item_after_child_end() {
    let mut driver = driver_with_children(&[RUNNING]);
    let item = "item#part";
    lines(&mut driver, &[command("item/started", RUNNING, item)]);
    assert!(drained(&lines(&mut driver, &[child_end(RUNNING)])).is_empty());
    lines(&mut driver, &[command_approval(41, RUNNING, item)]);

    assert_eq!(
        lines(&mut driver, &[resolved(41)]),
        [
            Out::Cancelled {
                request_id: format!("{item}#41")
            },
            Out::Background(Background::Ended(RUNNING.into())),
        ]
    );
    assert!(drained(&lines(&mut driver, &[command("item/completed", RUNNING, item)])).is_empty());
}
