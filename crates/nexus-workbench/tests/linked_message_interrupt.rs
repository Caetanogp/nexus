use crate::support;

use nexus_workbench::event::{Decision, SessionAgent, ThreadStatus, TurnStatus, WbEvent};
use nexus_workbench::{Config, Limits, MessageStatus};
use serde_json::{Value, json};
use support::watch::{Endpoint, first_endpoint, mcp_call, record_launches};
use support::*;

fn setup_interrupt(name: &str) -> Setup {
    let s = setup(
        name,
        Limits {
            max_auto_turns: Some(6),
            ..bounded()
        },
    );
    record_launches(&s);
    s
}

async fn send_interrupt(at: &Endpoint, id: u64, tool: &str, child_id: &str, text: &str) -> (Value, bool) {
    mcp_call(
        at,
        id,
        tool,
        json!({"session_id": child_id, "text": text, "interrupt": true}),
    )
    .await
}

#[tokio::test]
async fn inbox_send_interrupts_a_claude_child_then_starts_the_message() {
    interrupt_child("interrupt-claude", SessionAgent::Claude, "slow Review", "inbox_send").await;
}

#[tokio::test]
async fn message_session_interrupts_a_codex_child_then_starts_the_message() {
    interrupt_child("interrupt-codex", SessionAgent::Codex, "queue-probe", "message_session").await;
}

#[tokio::test]
async fn inbox_send_cancels_an_acp_childs_approval_then_starts_the_message() {
    interrupt_child("interrupt-acp", SessionAgent::Antigravity, "run ls", "inbox_send").await;
}

async fn interrupt_child(name: &str, agent: SessionAgent, prompt: &str, tool: &str) {
    let s = setup_interrupt(name);
    let parent = root(&s, new_root(&s.project, "Lead")).await;
    let at = first_endpoint(&s).await;
    s.workbench
        .send(&parent.id, "slow Keep coordinating")
        .await
        .expect("keep the parent busy so child results cannot spend its budget");
    let worker = s
        .workbench
        .start_child(&parent.id, child(agent, prompt))
        .await
        .expect("create child");
    let ask = if agent == SessionAgent::Antigravity {
        Some(approval(&s.workbench, &worker.id).await)
    } else {
        wait_for(&s.workbench, &worker.id, |events| {
            events.iter().any(|row| match agent {
                SessionAgent::Claude => matches!(row.event, WbEvent::Text { .. }),
                SessionAgent::Codex => matches!(row.event, WbEvent::Tool { .. }),
                _ => unreachable!("expected a Claude or Codex fixture"),
            })
        })
        .await;
        None
    };
    let message = "Switch to the correct branch";
    let sent = if agent == SessionAgent::Claude {
        let args = json!({"session_id": worker.id, "text": message, "interrupt": true, "key": "redirect"});
        let ((first, first_error), (second, second_error)) =
            tokio::join!(mcp_call(&at, 1, tool, args.clone()), mcp_call(&at, 2, tool, args),);
        assert!(!first_error && !second_error, "{first} {second}");
        assert_eq!(first["message_id"], second["message_id"]);
        let (sent, retry) = if first["repeat"] == false {
            (first, second)
        } else {
            (second, first)
        };
        assert_eq!(retry["repeat"], true);
        assert_eq!(retry["interrupted"], false);
        sent
    } else {
        let (sent, error) = send_interrupt(&at, 1, tool, &worker.id, message).await;
        assert!(!error, "{sent}");
        sent
    };
    assert_eq!(sent["interrupted"], true);
    assert!(sent["message_id"].is_i64());

    let events = answered(&s.workbench, &worker.id, message).await;
    assert_eq!(turn_ends(&events), [TurnStatus::Interrupted, TurnStatus::Completed]);
    let message_id = sent["message_id"].as_i64().expect("inbox message id");
    let first_end = events
        .iter()
        .find(|row| matches!(row.event, WbEvent::TurnEnd { .. }))
        .expect("first end");
    let delivery = events
        .iter()
        .find(|row| {
            matches!(
                &row.event, WbEvent::User { inbox_ids, .. } if inbox_ids.contains(&message_id)
            )
        })
        .expect("inbox delivery");
    assert!(delivery.seq > first_end.seq);
    assert_eq!(users(&events).len(), 2, "there is no mid-turn steer");
    assert_eq!(launches_of(&s, &worker.id).len(), 1, "the child kept its process");
    assert_eq!(
        s.workbench
            .list_children(&parent.id)
            .expect("children")
            .limits
            .turns_left,
        Some(5)
    );
    if let Some(ask) = ask {
        assert!(events.iter().any(|row| matches!(
            &row.event,
            WbEvent::ApprovalResolved { request_id, decision: Decision::Expired, .. } if request_id == &ask
        )));
    }
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn the_interrupt_flag_is_ignored_for_an_idle_child() {
    let s = setup_interrupt("interrupt-finish-first");
    let parent = root(&s, new_root(&s.project, "Lead")).await;
    let at = first_endpoint(&s).await;
    let worker = s
        .workbench
        .start_child(&parent.id, child(SessionAgent::Claude, "relay"))
        .await
        .expect("create child");
    wait_for(&s.workbench, &worker.id, |events| {
        events.iter().any(|row| matches!(row.event, WbEvent::Text { .. }))
    })
    .await;
    trigger_with(&s, "relay", "END");
    wait_for(&s.workbench, &worker.id, |events| {
        turn_ends(events) == [TurnStatus::Completed]
    })
    .await;

    let message = "Take the next step";
    let (sent, error) = send_interrupt(&at, 1, "inbox_send", &worker.id, message).await;
    assert!(!error, "{sent}");
    assert_eq!(sent["interrupted"], false);
    let events = answered(&s.workbench, &worker.id, message).await;
    assert_eq!(turn_ends(&events), [TurnStatus::Completed, TurnStatus::Completed]);
    assert_eq!(launches_of(&s, &worker.id).len(), 1);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn a_parent_interrupt_waits_for_the_persons_turn_to_end() {
    let s = setup_interrupt("interrupt-person");
    let parent = root(&s, new_root(&s.project, "Lead")).await;
    let at = first_endpoint(&s).await;
    let worker = s
        .workbench
        .start_child(&parent.id, child(SessionAgent::Claude, "First step"))
        .await
        .expect("create child");
    answered(&s.workbench, &worker.id, "First step").await;
    s.workbench
        .send(&worker.id, "relay")
        .await
        .expect("person sends message");
    wait_for(&s.workbench, &worker.id, |events| {
        events
            .iter()
            .filter(|row| matches!(row.event, WbEvent::TurnStart { .. }))
            .count()
            == 2
    })
    .await;

    let (pullable, error) = send_interrupt(&at, 1, "inbox_send", &worker.id, "Context for later").await;
    assert!(!error, "{pullable}");
    assert_eq!(pullable["status"], "pending");
    let pulled = s.workbench.read_inbox(&worker.id, None).expect("read inbox");
    assert_eq!(
        pulled.message_ids,
        [pullable["message_id"].as_i64().expect("message id")]
    );

    let message = "Take the next step";
    let (sent, error) = send_interrupt(&at, 2, "inbox_send", &worker.id, message).await;
    assert!(!error, "{sent}");
    assert_eq!(sent["interrupted"], false);
    assert_eq!(sent["status"], "pending");
    let follow_up = "Then check the result";
    let (later, error) = mcp_call(
        &at,
        3,
        "message_session",
        json!({"session_id": worker.id, "text": follow_up}),
    )
    .await;
    assert!(!error, "{later}");
    assert_eq!(later["status"], "queued");

    trigger_with(&s, "relay", "END");
    let events = answered(&s.workbench, &worker.id, follow_up).await;
    let delivered: Vec<_> = events
        .iter()
        .flat_map(|row| match &row.event {
            WbEvent::User { inbox_ids, .. } => inbox_ids.as_slice(),
            _ => &[],
        })
        .copied()
        .collect();
    assert_eq!(
        delivered,
        [
            sent["message_id"].as_i64().expect("redirect message id"),
            later["message_id"].as_i64().expect("follow-up message id"),
        ]
    );
    let (carrier, _) = users(&events).pop().expect("inbox delivery");
    assert!(carrier.find(message).expect("redirect text") < carrier.find(follow_up).expect("follow-up text"));
    assert_eq!(turn_ends(&events), [TurnStatus::Completed; 3]);
    assert_eq!(launches_of(&s, &worker.id).len(), 1);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn a_parent_message_does_not_nudge_a_paused_inbox_queue() {
    let s = setup_with("interrupt-paused-nudge", bounded(), true, |config| Config {
        inbox_nudge: true,
        ..config
    });
    let parent = root(&s, new_root(&s.project, "Lead")).await;
    let worker = s
        .workbench
        .start_child(&parent.id, child(SessionAgent::Claude, "relay"))
        .await
        .expect("create child");
    wait_for(&s.workbench, &worker.id, |events| {
        events.iter().any(|row| matches!(row.event, WbEvent::Text { .. }))
    })
    .await;
    s.workbench
        .queue(&worker.id, "Person's next step")
        .await
        .expect("queue prompt");
    let events = s.workbench.events(&worker.id, 0).expect("child events");
    let seq = events
        .iter()
        .find(|row| matches!(&row.event, WbEvent::User { text, .. } if text == "Person's next step"))
        .expect("queued prompt")
        .seq;
    s.workbench.queue_hold(&worker.id, seq, true).expect("hold for editing");
    trigger_with(&s, "relay", "END");
    wait_for(&s.workbench, &worker.id, |events| {
        turn_ends(events) == [TurnStatus::Completed] && thread(&s.workbench, &worker.id).status == ThreadStatus::Idle
    })
    .await;

    let sent = s
        .workbench
        .message_session(&parent.id, &worker.id, "Context for later")
        .await
        .expect("send");
    assert_eq!(sent.status, MessageStatus::Queued);
    let events = s.workbench.events(&worker.id, 0).expect("child events");
    assert!(
        !users(&events)
            .iter()
            .any(|(text, _)| text.contains("waits in your inbox"))
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn both_inbox_send_and_message_session_refuse_interrupting_a_peer() {
    let s = setup_interrupt("interrupt-peer");
    root(&s, new_root(&s.project, "Lead")).await;
    let at = first_endpoint(&s).await;
    let peer = root(&s, new_root(&s.project, "Peer")).await;
    s.workbench
        .send(&peer.id, "slow Inspect")
        .await
        .expect("start peer turn");
    wait_for(&s.workbench, &peer.id, |events| {
        events
            .iter()
            .filter(|row| matches!(row.event, WbEvent::TurnStart { .. }))
            .count()
            == 2
    })
    .await;
    for (id, tool) in [(1, "inbox_send"), (2, "message_session")] {
        let (sent, error) = send_interrupt(&at, id, tool, &peer.id, "Redirect").await;
        assert!(error, "{sent}");
        assert_eq!(sent["code"], "bad_input");
        assert_eq!(sent["message"], "interrupt is only for a direct local child.");
    }
    let events = s.workbench.events(&peer.id, 0).expect("peer events");
    assert_eq!(turn_ends(&events), [TurnStatus::Completed]);
    assert!(!events.iter().any(|row| matches!(row.event, WbEvent::InboxSent { .. })));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}
