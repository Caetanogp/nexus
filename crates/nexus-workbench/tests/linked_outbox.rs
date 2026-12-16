//! A session's messages waiting in another session's inbox: `edit_message` rewrites or takes one back while it waits,
//! and `message_status` says how far it got.
use crate::support;
use nexus_workbench::event::{InboxStatus, WbEvent};
use nexus_workbench::{Limits, MessageEdit, MessageProgress, MessageStatus, OrchCode};
use support::*;

#[tokio::test]
async fn a_sender_edits_cancels_and_tracks_its_queued_messages() {
    let s = setup(
        "peer-outbox",
        Limits {
            max_auto_turns: Some(5),
            ..bounded()
        },
    );
    s.host
        .extra
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert("FAKE_CLAUDE_SLOW_MS".into(), "1500".into());
    let a = root(&s, new_root(&s.project, "Lead")).await;
    let b = root(&s, new_root(&s.project, "Worker")).await;
    let other = root(&s, new_root(&s.project, "Other")).await;
    s.workbench.send(&b.id, "slow work").await.expect("start a long turn");
    wait_for(&s.workbench, &b.id, |events| {
        events
            .iter()
            .filter(|e| matches!(e.event, WbEvent::TurnStart { .. }))
            .count()
            == 2
    })
    .await;
    let first = s
        .workbench
        .message_session(&a.id, &b.id, "Review the summary.")
        .await
        .expect("queued");
    let second = s
        .workbench
        .message_session(&a.id, &b.id, "And the tests.")
        .await
        .expect("queued");
    assert_eq!(first.status, MessageStatus::Queued);
    let (first, second) = (first.message_id.expect("id"), second.message_id.expect("id"));
    assert_eq!(
        s.workbench.message_status(&a.id, &b.id, first).expect("status"),
        MessageProgress::Queued
    );

    // Only the session that wrote it may touch it.
    let refused = s
        .workbench
        .edit_message(&other.id, &b.id, first, MessageEdit::Cancel)
        .expect_err("not its message");
    assert_eq!(refused.code, OrchCode::NotYourSession);

    s.workbench
        .edit_message(
            &a.id,
            &b.id,
            first,
            MessageEdit::Rewrite("Review the new summary.".into()),
        )
        .expect("rewrite while it waits");
    s.workbench
        .edit_message(&a.id, &b.id, second, MessageEdit::Cancel)
        .expect("take it back");
    assert_eq!(
        s.workbench.message_status(&a.id, &b.id, second).expect("status"),
        MessageProgress::Cancelled
    );

    // The rewrite runs as the next turn, framed; the cancelled one never does. Both changes are the inbox's, logged
    // as inbox events, never as the person's queue edits.
    let events = wait_for(&s.workbench, &b.id, |events| turn_ends(events).len() == 3).await;
    assert!(events.iter().any(|e| matches!(
        &e.event,
        WbEvent::InboxEdited { inbox_id, text } if *inbox_id == first && text == "Review the new summary."
    )));
    assert!(events.iter().any(|e| matches!(
        &e.event,
        WbEvent::InboxState { inbox_id, state: InboxStatus::Cancelled, reason: Some(reason), .. }
            if *inbox_id == second && reason == "sender"
    )));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e.event, WbEvent::QueueEdit { .. } | WbEvent::QueueCancel { .. }))
    );
    let carried: Vec<&Vec<i64>> = events
        .iter()
        .filter_map(|e| match &e.event {
            WbEvent::User { inbox_ids, .. } if !inbox_ids.is_empty() => Some(inbox_ids),
            _ => None,
        })
        .collect();
    assert_eq!(carried, [&vec![first]]);
    assert!(matches!(
        s.workbench.message_status(&a.id, &b.id, first).expect("status"),
        MessageProgress::Delivered | MessageProgress::Read
    ));
    // Once its agent has it, it can't change.
    let late = s
        .workbench
        .edit_message(&a.id, &b.id, first, MessageEdit::Rewrite("Too late.".into()))
        .expect_err("already delivered");
    assert_eq!(late.code, OrchCode::BadInput);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}
