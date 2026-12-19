//! Dormant sessions (archived or settled, `snooze.rs`): only the person's own message starts a turn in one. Another
//! session brings it back first with the app action `session.restore`.

use crate::support;
use nexus_workbench::{OrchCode, ThreadPatch};
use support::*;

fn rest(settled: bool) -> ThreadPatch {
    ThreadPatch {
        archived: (!settled).then_some(true),
        settled: settled.then_some(true),
        ..ThreadPatch::default()
    }
}

fn back() -> ThreadPatch {
    ThreadPatch {
        archived: Some(false),
        settled: Some(false),
        ..ThreadPatch::default()
    }
}

/// The person's own message brings an archived or settled session back to the active list, and it runs.
#[tokio::test]
async fn the_persons_message_brings_a_dormant_session_back() {
    for settled in [false, true] {
        let s = setup(&format!("dormant-person-{settled}"), bounded());
        let session = root(&s, new_root(&s.project, "Build it")).await;
        s.workbench.update(&session.id, rest(settled)).expect("put it to rest");
        assert!(thread(&s.workbench, &session.id).dormant());

        s.workbench
            .send(&session.id, "Go on.")
            .await
            .expect("the person writes");
        wait_for(&s.workbench, &session.id, |events| turn_ends(events).len() == 2).await;
        assert!(!thread(&s.workbench, &session.id).dormant());
        s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(s.root);
    }
}

/// Another session's message to an archived or settled peer is refused with `dormant` before anything is logged, and
/// says how to bring it back. Once restored, the same message goes.
#[tokio::test]
async fn a_peers_message_to_a_dormant_session_is_refused_until_it_is_restored() {
    let s = setup("dormant-peer", bounded());
    let lead = root(&s, new_root(&s.project, "Lead")).await;
    let worker = root(&s, new_root(&s.project, "Worker")).await;
    let rows = |s: &Setup| s.workbench.events(&worker.id, 0).expect("events").len();
    for settled in [false, true] {
        s.workbench.update(&worker.id, rest(settled)).expect("put it to rest");
        let before = rows(&s);
        let refused = s
            .workbench
            .message_session(&lead.id, &worker.id, "Check this.")
            .await
            .expect_err("a dormant session takes no message");
        assert_eq!(refused.code, OrchCode::Dormant, "{}", refused.message);
        assert!(refused.message.contains("session.restore"), "{}", refused.message);
        let word = if settled { "settled" } else { "archived" };
        assert!(refused.message.contains(word), "{}", refused.message);
        assert_eq!(rows(&s), before, "a refused message wrote a row");
        assert!(thread(&s.workbench, &worker.id).dormant());
        s.workbench.update(&worker.id, back()).expect("restore it");
    }
    s.workbench
        .message_session(&lead.id, &worker.id, "Check this.")
        .await
        .expect("a restored session takes the message");
    wait_for(&s.workbench, &worker.id, |events| turn_ends(events).len() == 2).await;
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}
