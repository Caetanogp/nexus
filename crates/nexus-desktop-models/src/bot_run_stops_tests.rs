use nexus_client::bot_sessions::read_card;
use serde_json::{Value, json};

use super::*;

fn stop(fields: Value) -> Option<(String, String)> {
    let mut card = json!({ "id": "r", "botId": "bot_1", "queuedAt": "2026-12-18T09:00:00Z" });
    card.as_object_mut()
        .expect("an object")
        .extend(fields.as_object().expect("an object").clone());
    not_started(&read_card(&card).expect("a card"))
}

fn said(title: &str, detail: &str) -> Option<(String, String)> {
    Some((title.into(), detail.into()))
}

#[test]
fn a_refused_cloud_account_says_cloud_machines_are_not_available() {
    let reason = json!({ "code": "cloud_unavailable" });
    for status in ["failed", "expired"] {
        assert_eq!(
            stop(json!({ "status": status, "attempt": 1, "reason": reason })),
            said("It couldn't start", "Cloud machines aren't available right now.")
        );
    }
}

#[test]
fn a_run_whose_attempts_did_not_start_says_why_and_how_often_it_tried() {
    let expired = |code: Value, attempt: u32| {
        let reason = json!({ "code": "start_failed", "errorCode": code });
        stop(json!({ "status": "expired", "attempt": attempt, "reason": reason }))
    };
    assert_eq!(
        expired(json!("cloud_capacity"), 3),
        said("It did not start", "No cloud machine was free. It tried 3 times.")
    );
    assert_eq!(
        expired(json!("cloud_busy"), 1),
        said(
            "It did not start",
            "The cloud was busy starting machines. It tried once."
        )
    );
    assert_eq!(
        expired(Value::Null, 3),
        said("It did not start", "The cloud provider failed. It tried 3 times.")
    );
}

#[test]
fn without_a_reason_the_run_tells_a_long_wait_from_spent_attempts() {
    assert_eq!(
        stop(json!({ "status": "expired" })),
        said("It did not start", "It waited more than 6 hours.")
    );
    assert_eq!(
        stop(json!({ "status": "expired", "attempt": 3 })),
        said("It did not start", "It tried 3 times.")
    );
}

#[test]
fn a_run_that_started_or_simply_failed_is_not_a_start_problem() {
    assert_eq!(
        stop(json!({ "status": "expired", "attempt": 1, "startedAt": "2026-12-18T09:00:05Z" })),
        None
    );
    assert_eq!(stop(json!({ "status": "failed", "attempt": 1 })), None);
    assert_eq!(
        stop(json!({ "status": "failed", "reason": { "code": "budget_limit" } })),
        None
    );
}
