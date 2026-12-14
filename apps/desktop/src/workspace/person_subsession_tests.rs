use super::*;
use core::prelude::v1::test;
use serde_json::json;

fn summary(title: &str) -> serde_json::Value {
    json!({
        "id": "t_lead", "projectId": "p", "title": title, "agent": "claude", "model": null,
        "permissionMode": "acceptEdits", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": 0, "updatedAt": 0, "archived": false,
        "parentThreadId": null, "orchestration": true,
    })
}

/// A session that may start subsessions: its subsessions on, in Auto-accept edits.
fn session() -> CodeSession {
    let summary: ThreadSummary = serde_json::from_value(summary("Lead")).expect("summary");
    let session = CodeSession::of(summary);
    assert!(session.orchestration);
    session
}

#[test]
fn the_persons_own_message_with_words_offers_it_in_a_session_that_starts_subsessions() {
    assert!(offered(&session(), true, "Write the tax-rule tests"));
    // Not one that takes no Rewind or Edit: a message from another session, a rewound one, or one in a session this
    // build does not run.
    assert!(!offered(&session(), false, "Write the tax-rule tests"));
    assert!(!offered(&session(), true, "  \n"));
}

#[test]
fn a_session_that_starts_no_subsessions_does_not_offer_it() {
    let refused: [fn(&mut CodeSession); 6] = [
        |s| s.orchestration = false,
        |s| s.mode = PermissionMode::Plan,
        |s| s.at_depth_limit = true,
        |s| s.side_chat = true,
        |s| s.archived = true,
        |s| s.saved_provider = true,
    ];
    for (ix, change) in refused.iter().enumerate() {
        let mut session = session();
        change(&mut session);
        assert!(!offered(&session, true, "Build it"), "case {ix}");
    }
}

#[test]
fn it_asks_the_core_to_start_the_text_under_the_session() {
    assert_eq!(
        start_call("t_lead", "Write the tax-rule tests"),
        (
            "wb_subsession_start",
            json!({ "threadId": "t_lead", "text": "Write the tax-rule tests" })
        )
    );
}

#[test]
fn the_notice_names_what_started_or_says_why_not() {
    assert_eq!(
        outcome(&Ok(summary("Tax-rule tests"))),
        "Started “Tax-rule tests” as a subsession."
    );
    assert_eq!(outcome(&Ok(json!(null))), "Started a subsession.");
    assert_eq!(
        outcome(&Err("Subsessions go 1 levels deep at most.".into())),
        "Couldn't start the subsession: Subsessions go 1 levels deep at most."
    );
}
