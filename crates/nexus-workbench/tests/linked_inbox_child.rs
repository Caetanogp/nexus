//! `message_child` when the inbox rejects a write or a message.
use crate::support;
use nexus_workbench::event::{SessionAgent, WbEvent};
use nexus_workbench::{MessageStatus, OrchCode, ThreadPatch};
use rusqlite::{Connection, params};
use support::*;

fn database(s: &Setup) -> Connection {
    Connection::open(s.root.join("workbench.sqlite3")).expect("the workbench's database")
}

/// The carrier row and the claim for a steer commit together. When the claim fails, the message stays in the inbox
/// and no carrier row names it.
#[tokio::test]
async fn a_steer_whose_delivery_fails_writes_no_row_that_names_its_message() {
    let s = setup("inbox-steer-atomic", bounded());
    let lead = root(&s, new_root(&s.project, "Lead")).await.id;
    let worker = s
        .workbench
        .start_child(&lead, child(SessionAgent::Claude, "slow nostep hold Build it"))
        .await
        .expect("start the worker")
        .id;
    wait_for(&s.workbench, &worker, |events| {
        events.iter().any(|row| matches!(row.event, WbEvent::Read { .. })) && turn_ends(events).is_empty()
    })
    .await;
    let db = database(&s);
    db.execute_batch(
        "create trigger fail_claim before update of delivered_seq on inbox when new.delivered_seq is not null \
         begin select raise(abort, 'the disk went away'); end;",
    )
    .expect("the failing write");

    let sent = s
        .workbench
        .message_child(&lead, &worker, "Check the build")
        .await
        .expect("the message waits in the inbox");
    assert_ne!(sent.status, MessageStatus::Steered);
    let id = sent.message_id.expect("an inbox id");
    let events = s.workbench.events(&worker, 0).expect("events");
    let carriers: Vec<i64> = events
        .iter()
        .filter(|row| matches!(&row.event, WbEvent::User { inbox_ids, .. } if inbox_ids.contains(&id)))
        .map(|row| row.seq)
        .collect();
    assert!(carriers.is_empty(), "rows {carriers:?} name a message that still waits");
    let state: String = db
        .query_row("select state from inbox where id = ?1", [id], |row| row.get(0))
        .expect("the message");
    assert_eq!(state, "pending");
    db.execute_batch("drop trigger fail_claim;").expect("the disk is back");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// An archived or settled child takes no message from its parent: it is refused before the inbox, writes no row, and
/// leaves the child dormant. Only `session.restore` (or the person) brings it back.
#[tokio::test]
async fn a_message_to_a_dormant_child_is_refused_and_leaves_it_dormant() {
    let s = setup("inbox-dormant-refused", bounded());
    let lead = root(&s, new_root(&s.project, "Lead")).await.id;
    let worker = finished_child(&s, &lead, child(SessionAgent::Claude, "Build it"))
        .await
        .id;
    let rows = |s: &Setup| s.workbench.events(&worker, 0).expect("events").len();
    for patch in [
        ThreadPatch {
            archived: Some(true),
            ..ThreadPatch::default()
        },
        ThreadPatch {
            archived: Some(false),
            settled: Some(true),
            ..ThreadPatch::default()
        },
    ] {
        s.workbench.update(&worker, patch).expect("put the worker to rest");
        let before = rows(&s);
        let refused = s
            .workbench
            .message_child(&lead, &worker, "Wake up")
            .await
            .expect_err("a dormant child takes no message");
        assert_eq!(refused.code, OrchCode::Dormant, "{}", refused.message);
        assert!(refused.message.contains("session.restore"), "{}", refused.message);
        assert!(
            thread(&s.workbench, &worker).dormant(),
            "a refused message brought it back"
        );
        assert_eq!(rows(&s), before, "a refused message wrote a row");
    }
    let pending: i64 = database(&s)
        .query_row(
            "select count(*) from inbox where thread_id = ?1 and state = 'pending'",
            params![worker],
            |row| row.get(0),
        )
        .expect("the inbox");
    assert_eq!(pending, 0, "a refused message waits in the inbox");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}
