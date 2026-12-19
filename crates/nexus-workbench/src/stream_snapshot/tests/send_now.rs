use super::{Arc, Emit, Instant, Live, Out, Owner, Protocol, SessionAgent, WbEvent, Workbench, fixture_for, json};
use crate::driver::Start;
use crate::event::DeltaUpdate;
use crate::event::PermissionMode;
use crate::{Input, SendContext};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;

fn fixture_with_input() -> (Workbench, Arc<Owner>, Arc<Live>, UnboundedReceiver<Input>) {
    let (wb, owner, _) = fixture_for(SessionAgent::Codex);
    let mut driver = crate::codex::Driver::new(&Start {
        mode: PermissionMode::Default,
        model: None,
        effort: None,
        fast: false,
        native_id: "native",
        resume: false,
        fork: false,
        cwd: "/fixture",
        rewind: None,
        rewind_required: false,
        on_subscription: false,
        instructions: None,
        prompt: None,
        name: None,
    });
    driver.open();
    driver.read(r#"{"id":2,"result":{"thread":{"id":"native"}}}"#);
    driver.read(r#"{"method":"turn/started","params":{"threadId":"native","turn":{"id":"turn"}}}"#);
    let (mut live, input) = crate::test_live::test_live(driver);
    Arc::get_mut(&mut live).expect("unregistered producer").agent = SessionAgent::Codex;
    wb.inner
        .live
        .lock()
        .expect("live registry")
        .insert("side".into(), live.clone());
    (wb, owner, live, input)
}

fn read(wb: &Workbench, live: &Live, packet: Value) {
    wb.outs("side", live, live.read_output(Some(&packet.to_string())))
        .expect("handle Codex packet");
}

fn notification(method: &str, turn: &str, mut params: Value) -> Value {
    params["threadId"] = json!("native");
    params["turnId"] = json!(turn);
    json!({"method":method,"params":params})
}

fn delta(turn: &str, id: &str, text: &str) -> Value {
    notification("item/agentMessage/delta", turn, json!({"itemId":id,"delta":text}))
}

fn reply(method: &str, turn: &str, id: &str, text: &str) -> Value {
    notification(
        method,
        turn,
        json!({"item":{"type":"agentMessage","id":id,"text":text}}),
    )
}

fn echo(turn: &str, request: &Value) -> Value {
    notification(
        "item/completed",
        turn,
        json!({"item":{"type":"userMessage","id":format!("input-{}", request["id"]),
            "clientId":request["params"]["clientUserMessageId"],"content":request["params"]["input"]}}),
    )
}

async fn send_now(wb: &Workbench, input: &mut UnboundedReceiver<Input>, text: &str) -> (i64, Value) {
    let seq = wb
        .send_logged(
            "side",
            text,
            vec![],
            None,
            true,
            SendContext {
                queued: true,
                ..Default::default()
            },
        )
        .await
        .expect("queue follow-up")
        .expect("queued row");
    wb.queue_steer("side", seq).expect("send queued follow-up");
    let packet = sent_steer(input);
    assert_eq!(packet["params"]["input"][0]["text"], text);
    (seq, packet)
}

fn sent_steer(input: &mut UnboundedReceiver<Input>) -> Value {
    while let Ok(Input::Line(line)) = input.try_recv() {
        let packet: Value = serde_json::from_str(&line).expect("Codex request");
        if packet["method"] == "turn/steer" {
            return packet;
        }
    }
    panic!("expected a steer request");
}

#[tokio::test(start_paused = true)]
async fn send_now_withdraws_only_lead_drafts_before_the_echo() {
    let (wb, owner, live, mut input) = fixture_with_input();
    let flush = || wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);
    let snapshot = || wb.thread_stream("side", 0).expect("snapshot");

    read(&wb, &live, delta("turn", "shared", "Visible lead"));
    wb.handle(
        "side",
        &live,
        Out::Delta {
            id: "shared".into(),
            parent: Some("task".into()),
            text: "Visible child".into(),
        },
    )
    .expect("publish child draft");
    flush();
    let (seq, request) = send_now(&wb, &mut input, "Use the updated prompt").await;
    read(&wb, &live, delta("turn", "held", "Starts after the request"));
    assert_eq!(snapshot().messages.len(), 3);

    let tagged = echo("turn", &request);
    read(&wb, &live, tagged.clone());
    let after = snapshot();
    assert_eq!(after.messages.len(), 1);
    assert_eq!(after.messages[0].parent.as_deref(), Some("task"));
    assert!(
        after
            .events
            .iter()
            .any(|row| matches!(row.event, WbEvent::Read { seq: read } if read == seq))
    );

    read(&wb, &live, delta("turn", "next", "New reply"));
    read(&wb, &live, tagged);
    read(&wb, &live, delta("turn", "held", "late tail"));
    let mut unscoped_start = reply("item/started", "turn", "unknown", "");
    unscoped_start["params"]["turnId"] = Value::Null;
    read(&wb, &live, unscoped_start);
    let mut unscoped_tail = delta("turn", "unknown", "unscoped tail");
    unscoped_tail["params"]["turnId"] = Value::Null;
    read(&wb, &live, unscoped_tail);
    read(&wb, &live, delta("turn", "next", " continues"));
    // The withdrawal clears the draft. A later whole reply still appears in the transcript.
    read(&wb, &live, reply("item/completed", "turn", "shared", "Visible lead"));
    wb.events("side", 0).expect("reload transcript");
    flush();

    let after = snapshot();
    assert_eq!(after.messages.len(), 2);
    assert!(
        after
            .messages
            .iter()
            .any(|m| m.id == "next" && m.text == "New reply continues")
    );
    assert!(
        after
            .messages
            .iter()
            .any(|m| m.id == "shared" && m.parent.as_deref() == Some("task"))
    );
    assert!(
        after
            .events
            .iter()
            .any(|row| matches!(&row.event, WbEvent::Text { id, text, parent: None }
        if id == "shared" && text == "Visible lead"))
    );

    let visible = owner.emitted.lock().expect("live pushes");
    let withdrawals: Vec<_> = visible
        .iter()
        .filter_map(|emit| match emit {
            Emit::Delta(delta) if matches!(delta.update(), DeltaUpdate::Withdraw) => {
                Some((delta.id.as_str(), delta.parent.as_deref()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(withdrawals, [("held", None), ("shared", None)]);
    assert!(visible.iter().any(|emit| matches!(emit, Emit::Delta(delta)
        if delta.id == "shared" && delta.parent.is_none() && delta.text == "Visible lead")));
    assert!(!visible.iter().any(|emit| matches!(emit, Emit::Delta(delta)
        if delta.id == "held" && !matches!(delta.update(), DeltaUpdate::Withdraw))));
    assert!(visible.iter().any(|emit| matches!(emit, Emit::Delta(delta)
        if delta.id == "next" && delta.text == "New reply continues")));
    assert!(
        !visible
            .iter()
            .any(|emit| matches!(emit, Emit::Delta(delta) if delta.id == "unknown"))
    );
}

#[tokio::test(start_paused = true)]
async fn a_newer_send_now_withdraws_the_draft_that_started_after_an_older_echo() {
    let (wb, _, live, mut input) = fixture_with_input();
    let snapshot = || wb.thread_stream("side", 0).expect("snapshot");
    read(&wb, &live, delta("turn", "old", "Before either steer"));
    let (older_seq, older) = send_now(&wb, &mut input, "Use the first update").await;
    let (newer_seq, newer) = send_now(&wb, &mut input, "Use the second update").await;

    read(&wb, &live, echo("turn", &older));
    assert!(snapshot().messages.is_empty());
    read(&wb, &live, delta("turn", "new", "After the first echo"));
    assert_eq!(snapshot().messages[0].id, "new");

    read(&wb, &live, echo("turn", &newer));
    let after = snapshot();
    assert!(after.messages.is_empty());
    let reads: Vec<_> = after
        .events
        .iter()
        .filter_map(|row| match row.event {
            WbEvent::Read { seq } => Some(seq),
            _ => None,
        })
        .collect();
    assert_eq!(reads, [older_seq, newer_seq]);
}

#[tokio::test(start_paused = true)]
async fn after_send_now_a_turn_scoped_delta_can_start_a_draft_without_a_thread_id() {
    let (wb, _, live, mut input) = fixture_with_input();
    read(&wb, &live, delta("turn", "old", "Before the steer"));
    let (_, request) = send_now(&wb, &mut input, "Use the updated prompt").await;
    read(&wb, &live, echo("turn", &request));

    let mut current = delta("turn", "new", "After the steer");
    current["params"]
        .as_object_mut()
        .expect("delta params")
        .remove("threadId");
    read(&wb, &live, current);
    let after = wb.thread_stream("side", 0).expect("snapshot");
    assert_eq!(after.messages.len(), 1);
    assert_eq!(after.messages[0].id, "new");
    assert_eq!(after.messages[0].text, "After the steer");
}

#[tokio::test(start_paused = true)]
async fn send_now_older_rejected_and_carried_receipts_keep_current_drafts() {
    let (wb, owner, live, mut input) = fixture_with_input();
    let snapshot = || wb.thread_stream("side", 0).expect("snapshot");
    read(&wb, &live, delta("turn", "old", "Before the steers"));

    let (older_seq, older) = send_now(&wb, &mut input, "Same words").await;
    let (newer_seq, newer) = send_now(&wb, &mut input, "Same words").await;
    read(&wb, &live, echo("wrong-turn", &newer));
    assert_eq!(snapshot().messages[0].id, "old");

    read(&wb, &live, echo("turn", &newer));
    let after_newer = snapshot();
    assert!(after_newer.messages.is_empty());
    let reads: Vec<_> = after_newer
        .events
        .iter()
        .filter_map(|row| match row.event {
            WbEvent::Read { seq } if seq == older_seq || seq == newer_seq => Some(seq),
            _ => None,
        })
        .collect();
    assert_eq!(reads, [newer_seq]);
    read(&wb, &live, reply("item/started", "turn", "current", ""));
    read(&wb, &live, delta("turn", "current", "After the newer steer"));
    read(&wb, &live, echo("turn", &older));
    assert!(
        snapshot()
            .events
            .iter()
            .any(|row| matches!(row.event, WbEvent::Read { seq } if seq == older_seq))
    );
    assert_eq!(snapshot().messages[0].id, "current");

    let (carried_seq, carried) = send_now(&wb, &mut input, "Accepted for later").await;
    read(&wb, &live, json!({"id":carried["id"],"result":{"turnId":"turn"}}));
    let (_, rejected) = send_now(&wb, &mut input, "Rejected for now").await;
    read(
        &wb,
        &live,
        json!({"id":rejected["id"],"error":{"message":"no active turn to steer"}}),
    );
    read(&wb, &live, echo("turn", &rejected));
    assert_eq!(snapshot().messages[0].id, "current");

    read(
        &wb,
        &live,
        notification(
            "turn/completed",
            "turn",
            json!({"turn":{"id":"turn","status":"completed"}}),
        ),
    );
    read(
        &wb,
        &live,
        notification("turn/started", "successor", json!({"turn":{"id":"successor"}})),
    );
    read(&wb, &live, delta("successor", "fresh", "Successor draft"));
    read(&wb, &live, echo("successor", &carried));
    let after = snapshot();
    assert_eq!(after.messages.len(), 1);
    assert_eq!(after.messages[0].text, "Successor draft");
    assert!(
        after
            .events
            .iter()
            .any(|row| matches!(row.event, WbEvent::Read { seq } if seq == carried_seq))
    );

    let visible = owner.emitted.lock().expect("live pushes");
    let withdrawn: Vec<_> = visible
        .iter()
        .filter_map(|emit| match emit {
            Emit::Delta(delta) if matches!(delta.update(), DeltaUpdate::Withdraw) => Some(delta.id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(withdrawn, ["old"]);
}

#[tokio::test(start_paused = true)]
async fn send_now_does_not_withdraw_on_a_denial_reason_echo() {
    let (wb, owner, live, mut input) = fixture_with_input();
    read(&wb, &live, delta("turn", "lead", "Still drafting"));
    let mut approval = notification("item/fileChange/requestApproval", "turn", json!({"itemId":"edit"}));
    approval["id"] = json!(42);
    read(&wb, &live, approval);
    live.tell(crate::driver::Say::Deny {
        request_id: "edit#42".into(),
        message: Some("Decline reason".into()),
    });
    let request = sent_steer(&mut input);
    read(&wb, &live, json!({"id":request["id"],"result":{"turnId":"turn"}}));
    read(&wb, &live, echo("turn", &request));

    let snapshot = wb.thread_stream("side", 0).expect("snapshot");
    assert_eq!(snapshot.messages[0].text, "Still drafting");
    assert!(
        owner
            .emitted
            .lock()
            .expect("live pushes")
            .iter()
            .all(|emit| { !matches!(emit, Emit::Delta(delta) if matches!(delta.update(), DeltaUpdate::Withdraw)) })
    );
}
