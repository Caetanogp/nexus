//! Cross-provider peer messages and subscriptions use two unrelated, explicitly enabled local sessions.
use crate::support;
use nexus_workbench::event::{PermissionMode, Sender, SessionAgent, WbEvent};
use nexus_workbench::{Limits, MessageStatus, NewThread, OrchCode, ThreadPatch};
use support::*;

#[tokio::test]
async fn peers_exchange_messages_and_spend_both_automatic_turn_budgets() {
    let s = setup(
        "peer-messages",
        Limits {
            max_auto_turns: Some(2),
            ..bounded()
        },
    );
    let a = root(&s, new_root(&s.project, "Lead")).await;
    let b = root(
        &s,
        NewThread {
            agent: SessionAgent::Codex,
            ..new_root(&s.project, "Worker")
        },
    )
    .await;
    let off = root(
        &s,
        NewThread {
            orchestration: false,
            ..new_root(&s.project, "Private work")
        },
    )
    .await;
    let listed = s.workbench.list_sessions_all(&a.id).expect("list enabled sessions");
    assert!(listed.iter().any(|row| row.session_id == b.id));
    assert!(!listed.iter().any(|row| row.session_id == off.id));
    assert!(s.workbench.message_session(&a.id, &off.id, "Read this").await.is_err());
    for (sender, target) in [(&a, &b), (&b, &a)] {
        s.workbench
            .message_session(&sender.id, &target.id, "Review the summary.")
            .await
            .expect("send a peer message");
        let events = wait_for(&s.workbench, &target.id, |events| turn_ends(events).len() == 2).await;
        let from = Some(Sender::Session {
            thread_id: sender.id.clone(),
            title: sender.title.clone(),
        });
        assert!(
            users(&events)
                .iter()
                .any(|(text, by)| *by == from && text.contains("relation=\"peer\">Review the summary.<")),
            "{:?}",
            users(&events)
        );
    }
    assert_eq!(
        s.workbench
            .message_session(&a.id, &b.id, "Again")
            .await
            .expect_err("the automatic turn budget is exhausted")
            .code,
        OrchCode::Paused
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A peer at work gets the message in its inbox: never `busy`, never on the person's queue, and it runs as a framed
/// turn of its own once the current one ends.
#[tokio::test]
async fn a_busy_peer_gets_the_message_after_its_current_turn() {
    let s = setup("peer-queued", Limits::default());
    s.host
        .extra
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert("FAKE_CLAUDE_SLOW_MS".into(), "1500".into());
    let a = root(&s, new_root(&s.project, "Lead")).await;
    let b = root(&s, new_root(&s.project, "Worker")).await;
    s.workbench.send(&b.id, "slow work").await.expect("start a long turn");
    wait_for(&s.workbench, &b.id, |events| {
        events
            .iter()
            .filter(|e| matches!(e.event, WbEvent::TurnStart { .. }))
            .count()
            == 2
    })
    .await;
    let sent = s
        .workbench
        .message_session(&a.id, &b.id, "Review the summary.")
        .await
        .expect("a busy peer's inbox takes the message");
    assert_eq!(sent.status, MessageStatus::Queued);
    let message = sent.message_id.expect("an inbox id");
    let events = wait_for(&s.workbench, &b.id, |events| turn_ends(events).len() == 3).await;
    let slow_end = events
        .iter()
        .filter(|e| matches!(e.event, WbEvent::TurnEnd { .. }))
        .nth(1)
        .map(|e| e.seq)
        .expect("the slow turn ended");
    let accepted = events
        .iter()
        .find(|e| matches!(e.event, WbEvent::InboxSent { inbox_id, .. } if inbox_id == message))
        .map(|e| e.seq)
        .expect("the inbox logged it");
    assert!(accepted < slow_end, "taken while the slow turn ran");
    let carried = events
        .iter()
        .find(|e| matches!(&e.event, WbEvent::User { inbox_ids, .. } if inbox_ids == &[message]))
        .map(|e| e.seq)
        .expect("one row carried it");
    assert!(carried > slow_end, "delivered only after the slow turn");
    assert!(
        events
            .iter()
            .any(|e| e.seq > carried && matches!(e.event, WbEvent::TurnStart { .. })),
        "the message runs as the next turn"
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn a_subscription_delivers_only_the_next_result_once() {
    let s = setup("peer-subscribe", Limits::default());
    let watcher = root(&s, new_root(&s.project, "Prepare a report")).await;
    let worker = root(
        &s,
        NewThread {
            agent: SessionAgent::Codex,
            ..new_root(&s.project, "Earlier work")
        },
    )
    .await;
    s.workbench
        .subscribe_session(&watcher.id, &worker.id)
        .expect("subscribe to the worker");
    s.workbench
        .subscribe_session(&watcher.id, &worker.id)
        .expect("subscribe to the worker");
    assert_eq!(
        users(&s.workbench.events(&watcher.id, 0).expect("read watcher events")).len(),
        1
    );
    s.workbench
        .send(&worker.id, "First result")
        .await
        .expect("send a test turn");
    let events = wait_for(&s.workbench, &watcher.id, |events| turn_ends(events).len() == 2).await;
    let sent = users(&events);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].0, "Message 2 of this thread.");
    assert_eq!(
        sent[1].1,
        Some(Sender::Session {
            thread_id: worker.id.clone(),
            title: worker.title.clone()
        })
    );
    s.workbench
        .send(&worker.id, "Later work")
        .await
        .expect("send a test turn");
    wait_for(&s.workbench, &worker.id, |events| turn_ends(events).len() == 3).await;
    assert_eq!(
        users(&s.workbench.events(&watcher.id, 0).expect("read watcher events")).len(),
        2
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn a_peer_cannot_wake_a_stopped_session_or_raise_its_permission_level() {
    let s = setup("peer-permissions", Limits::default());
    let a = root(&s, new_root(&s.project, "Peer")).await;
    let b = root(
        &s,
        NewThread {
            permission_mode: PermissionMode::BypassPermissions,
            ..new_root(&s.project, "Elevated")
        },
    )
    .await;
    assert!(s.workbench.message_session(&a.id, &b.id, "Run this").await.is_err());
    s.workbench
        .update(
            &b.id,
            ThreadPatch {
                permission_mode: Some(PermissionMode::AcceptEdits),
                ..Default::default()
            },
        )
        .expect("lower the worker permission level");
    s.workbench.stop(&a.id).expect("stop the source session");
    assert!(s.workbench.message_session(&b.id, &a.id, "Wake up").await.is_err());
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn a_busy_subscriber_receives_the_result_it_requested_even_after_the_peer_moves_on() {
    let s = setup("peer-busy", Limits::default());
    let watcher = root(&s, new_root(&s.project, "Watch")).await;
    let worker = root(
        &s,
        NewThread {
            agent: SessionAgent::Codex,
            ..new_root(&s.project, "Work")
        },
    )
    .await;
    s.workbench.send(&watcher.id, "relay").await.expect("send a test turn");
    s.workbench
        .subscribe_session(&watcher.id, &worker.id)
        .expect("subscribe to the worker");
    s.workbench.send(&worker.id, "Second").await.expect("send a test turn");
    wait_for(&s.workbench, &worker.id, |events| turn_ends(events).len() == 2).await;
    s.workbench.send(&worker.id, "Third").await.expect("send a test turn");
    wait_for(&s.workbench, &worker.id, |events| turn_ends(events).len() == 3).await;
    end_relay(&s, &watcher.id).await;
    let events = wait_for(&s.workbench, &watcher.id, |events| turn_ends(events).len() >= 3).await;
    let peer_messages: Vec<_> = users(&events).into_iter().filter(|(_, from)| from.is_some()).collect();
    assert_eq!(peer_messages.len(), 1);
    assert_eq!(peer_messages[0].0, "Message 2 of this thread.");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}
