//! Results and subscribed results as inbox notes (agent inbox spec, phase 3): each batch and each subscribed result is
//! a row of the recipient's inbox with its state, and none of it shows as an agent message. No inbox event names a
//! note, and no `User` row lists one in `inbox_ids`: the `RESULTS_HEADER` row and the "Subscribed result" turn stay
//! what a desktop reads.
use crate::support;

use std::time::Duration;

use nexus_workbench::event::{InboxStatus, SessionAgent, StoredEvent, WbEvent};
use nexus_workbench::linked::results::{RESULTS_HEADER, receipt_of};
use nexus_workbench::store::InboxKind;
use nexus_workbench::{NewThread, Wait, WaitMode};
use support::*;

/// No inbox event, and no `User` row that carries inbox ids.
fn no_inbox_trace(events: &[StoredEvent]) {
    for stored in events {
        match &stored.event {
            WbEvent::InboxSent { .. } | WbEvent::InboxEdited { .. } | WbEvent::InboxState { .. } => {
                panic!("an inbox event: {stored:?}")
            }
            WbEvent::User { inbox_ids, .. } => assert!(inbox_ids.is_empty(), "{stored:?}"),
            _ => {}
        }
    }
}

/// A result message into an idle lead is one `result` note: delivered with its row, then read with it.
#[tokio::test]
async fn a_result_message_is_a_note_read_with_its_row() {
    let s = setup("notes-result-message", bounded());
    let lead = root(&s, new_root(&s.project, "Plan the release")).await;
    let a = start(&s, &lead.id, SessionAgent::Claude, "Builder A", "Build it").await;
    let events = wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    let row = events
        .iter()
        .find(|e| matches!(&e.event, WbEvent::User { text, from: Some(_), .. } if text.starts_with(RESULTS_HEADER)))
        .unwrap_or_else(|| panic!("no result row: {events:#?}"));
    until("the message is read", || !has_result(&s.workbench, &lead.id, &a.id)).await;
    let notes = s.workbench.inbox_notes(&lead.id, InboxKind::Result).expect("notes");
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note = &notes[0];
    assert_eq!(note.detail.as_deref(), Some(format!("message:{}", row.seq).as_str()));
    assert_eq!((note.state, note.delivered_seq), (InboxStatus::Read, Some(row.seq)));
    assert_eq!(note.sender_id, a.id);
    let WbEvent::User { text, .. } = &row.event else {
        unreachable!()
    };
    assert_eq!(&note.body, text, "the note holds the batch as it was said");
    no_inbox_trace(&s.workbench.events(&lead.id, 0).expect("events"));
    assert!(
        s.workbench
            .inbox_notes(&lead.id, InboxKind::Subscription)
            .expect("notes")
            .is_empty()
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// A wait's answer is one `result` note under its receipt: read when the tool result holds the answer whole.
#[tokio::test]
async fn a_wait_answer_is_a_note_read_by_its_receipt() {
    let s = setup("notes-result-wait", bounded());
    let lead = root_at_work(&s, new_root(&s.project, "relay Plan the release")).await;
    let a = start(&s, &lead.id, SessionAgent::Claude, "Builder A", "Build the changelog").await;
    let got = s
        .workbench
        .wait_children(
            &lead.id,
            Wait {
                session_ids: Some(vec![a.id.clone()]),
                timeout: Duration::from_secs(60),
                mode: WaitMode::All,
            },
        )
        .await
        .expect("an answer");
    assert_eq!(got.results.len(), 1, "{got:?}");
    let detail = format!("wait:{}", got.receipt);
    let note = |s: &Setup| {
        s.workbench
            .inbox_notes(&lead.id, InboxKind::Result)
            .expect("notes")
            .into_iter()
            .find(|note| note.detail.as_deref() == Some(detail.as_str()))
            .expect("the answer's note")
    };
    assert_eq!(
        note(&s).state,
        InboxStatus::Delivered,
        "on its way until the receipt is read"
    );
    let text = got.text();
    assert_eq!(receipt_of(&text), Some(got.receipt.as_str()));
    relay(&s, &lead.id, &text).await;
    until("the answer is read", || !has_result(&s.workbench, &lead.id, &a.id)).await;
    assert_eq!(note(&s).state, InboxStatus::Read);
    end_relay(&s, &lead.id).await;
    no_inbox_trace(&s.workbench.events(&lead.id, 0).expect("events"));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// A subscribed result waits as a `subscription` note and goes out as the same "Subscribed result" turn as before.
#[tokio::test]
async fn a_subscribed_result_is_a_note_delivered_as_before() {
    let s = setup("notes-subscription", nexus_workbench::Limits::default());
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
        .expect("subscribe");
    s.workbench.send(&worker.id, "First result").await.expect("a turn");
    let events = wait_for(&s.workbench, &watcher.id, |events| turn_ends(events).len() == 2).await;
    let (seq, text) = events
        .iter()
        .rev()
        .find_map(|e| match &e.event {
            WbEvent::User {
                text, from: Some(_), ..
            } => Some((e.seq, text.clone())),
            _ => None,
        })
        .expect("the subscribed result's row");
    assert_eq!(text, "Message 2 of this thread.");
    let notes = s
        .workbench
        .inbox_notes(&watcher.id, InboxKind::Subscription)
        .expect("notes");
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note = &notes[0];
    assert_eq!(
        (note.sender_id.as_str(), note.body.as_str(), note.detail.as_deref()),
        (worker.id.as_str(), "Message 2 of this thread.", Some("completed"))
    );
    assert_eq!((note.state, note.delivered_seq), (InboxStatus::Delivered, Some(seq)));
    no_inbox_trace(&events);
    // A message waits as before, apart from notes: the inbox's message reads never see a note.
    assert!(
        s.workbench
            .read_inbox(&watcher.id, None)
            .expect("read")
            .message_ids
            .is_empty()
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
