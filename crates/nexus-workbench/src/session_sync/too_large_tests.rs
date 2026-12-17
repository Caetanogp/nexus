use serde_json::{Value, json};

use super::{placeholder, placeholder_of};

fn shape(head: Value, bytes: usize) -> Value {
    serde_json::from_str(&placeholder(Some(&head), bytes)).expect("json")
}

#[test]
fn a_tool_result_keeps_its_call_and_says_it_was_left_out() {
    // As SQLite's `json_object` gives it: true reads as 1.
    let out = shape(
        json!({ "kind": "toolResult", "id": "t1", "parent": "p", "isError": 1 }),
        300 * 1024,
    );
    assert_eq!(
        out,
        json!({ "kind": "toolResult", "id": "t1", "parent": "p", "output": "Too large to show here (300 KiB).",
            "isError": true, "truncated": true, "omittedBytes": 300 * 1024 })
    );
}

#[test]
fn a_turn_end_keeps_its_status_and_names_the_error_only_for_an_error() {
    let failed = shape(json!({ "kind": "turnEnd", "turnId": "u", "status": "error" }), 2048);
    assert_eq!(failed["status"], "error");
    assert_eq!(failed["error"], "Too large to show here (2 KiB).");
    let done = shape(json!({ "kind": "turnEnd", "status": "completed" }), 2048);
    assert_eq!(done["status"], "completed");
    assert!(done.get("error").is_none());
}

#[test]
fn a_kind_the_timeline_cannot_place_becomes_a_notice() {
    for head in [
        json!({ "kind": "usage", "model": "m" }),
        json!({ "kind": "toolResult" }),
        json!({ "kind": "tool", "id": "t1" }),
        json!({ "kind": "futureEvent" }),
        json!({ "id": "x" }),
        json!("not an object"),
    ] {
        let out = shape(head.clone(), 10);
        assert_eq!(out["kind"], "notice", "{head}");
        assert_eq!(out["omittedBytes"], 10);
    }
    let text: Value = serde_json::from_str(&placeholder_of("not json")).expect("json");
    assert_eq!(text["kind"], "notice");
}

#[test]
fn a_long_field_is_left_out() {
    let out = shape(json!({ "kind": "text", "id": "i".repeat(2000), "parent": "p" }), 10);
    assert_eq!(out["kind"], "text");
    assert!(out.get("id").is_none());
    assert_eq!(out["parent"], "p");
    assert!(placeholder(Some(&out), 10).len() < 512);
}
