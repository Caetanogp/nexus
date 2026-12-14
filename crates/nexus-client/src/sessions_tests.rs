use serde_json::json;

use super::*;

const ID: &str = "cs_dddddddddddddddddddddddddddddddddddddddd";

#[test]
fn a_session_id_is_cs_and_forty_hex_digits() {
    assert!(valid_id(ID));
    for bad in ["cs_1", "cs_DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD", "../x", "", "t_1"] {
        assert!(!valid_id(bad), "{bad}");
    }
}

#[test]
fn reads_gateways_session_with_its_tree_and_place() {
    let session = session_of(json!({
        "id": ID, "state": "running", "repo": "acme/api", "threadId": "t_1", "location": "local",
        "computer": {"id": "c-1", "name": "Laptop"}, "machine": {"id": "cm_1", "state": "ready"},
        "startedBy": {"kind": "session", "id": "cs_parent"}, "parentSessionId": "cs_parent",
        "rootSessionId": "cs_root", "depth": 2, "fencingToken": 7, "createdAt": "2026-12-04T00:00:00Z",
    }))
    .expect("a session");
    assert_eq!(session.state, State::Running);
    assert_eq!(session.location, Some(Location::Local));
    assert_eq!(session.computer.as_ref().map(|c| c.id.as_str()), Some("c-1"));
    assert_eq!(session.machine_id(), Some("cm_1"));
    assert_eq!(session.parent_session_id.as_deref(), Some("cs_parent"));
    assert_eq!(session.root_session_id.as_deref(), Some("cs_root"));
    assert_eq!(session.depth, Some(2));
    assert_eq!(session.started_by, Some(StartedBy::session("cs_parent")));
}

#[test]
fn a_blank_text_is_none_so_a_blank_thread_does_not_read_as_started() {
    let session = session_of(json!({
        "id": ID, "state": "starting", "threadId": "  ", "error": " ", "repo": " acme/api ",
    }))
    .expect("a session");
    assert_eq!(session.thread_id, None);
    assert_eq!(session.error, None);
    assert_eq!(session.repo.as_deref(), Some("acme/api"));
}

#[test]
fn an_unknown_state_waits_and_a_bad_id_is_refused() {
    let session = session_of(json!({"id": ID, "state": "resizing"})).expect("a session");
    assert_eq!(session.state, State::Starting);
    assert!(!session.ended());
    assert!(!session.state.ended());
    assert!(State::Failed.ended() && State::Stopped.ended());
    assert!(session_of(json!({"id": ID, "state": "failed"})).is_ok_and(|session| session.ended()));
    assert!(session_of(json!({"id": "../x", "state": "running"})).is_err());
    assert!(session_of(json!([])).is_err());
    let list = rows(&json!({"sessions": [{"id": ID}, {"id": "bad"}, null]}));
    assert_eq!(list.len(), 1, "a row that is not a session is left out");
}
