use nexus_workbench::event::{Image, StoredEvent, WbEvent};
use serde_json::json;

use super::{Setup, arrived_in, carried_in, setup_project};

fn user(text: &str, images: usize) -> StoredEvent {
    StoredEvent {
        thread_id: "t_1".into(),
        seq: 1,
        at: 1,
        event: WbEvent::User {
            text: text.into(),
            images: (0..images)
                .map(|_| Image {
                    media_type: "image/png".into(),
                    data: "AA==".into(),
                    name: None,
                })
                .collect(),
            from: None,
            inbox_ids: Vec::new(),
        },
    }
}

#[test]
fn the_first_message_carried_the_images_only_when_it_has_them() {
    assert!(carried_in(&[user("Fix this", 2)], 2, "Fix this"));
    // Gateway's start won: the prompt alone.
    assert!(!carried_in(&[user("Fix this", 0)], 2, "Fix this"));
    // Files only: the host adds their paths to the text.
    assert!(carried_in(&[user("Fix this\n\n@files/notes.txt", 0)], 0, "Fix this"));
    assert!(!carried_in(&[user("Fix this", 0)], 0, "Fix this"));
    // No message yet: nothing went.
    assert!(!carried_in(&[], 1, "Fix this"));
}

#[test]
fn the_workspace_is_ready_once_the_setup_names_its_project() {
    assert_eq!(
        setup_project(&json!({ "state": "ready", "project": { "id": "p_1" } })),
        Setup::Ready("p_1".into())
    );
    assert_eq!(setup_project(&json!({ "state": "cloning" })), Setup::Waits);
    assert_eq!(setup_project(&json!({})), Setup::Waits);
    assert!(matches!(
        setup_project(&json!({ "state": "failed", "reason": "no access" })),
        Setup::Failed(reason) if reason == "no access"
    ));
    assert!(matches!(setup_project(&json!({ "state": "ready" })), Setup::Failed(_)));
}

/// A message that was on its way when Nexus closed goes again only when the session does not have it.
#[test]
fn a_message_that_arrived_before_the_quit_is_found_after_the_first_one() {
    let events = [user("Go on", 0), user("Check the tests\n\n@files/notes.txt", 0)];
    assert!(arrived_in(&events, "Check the tests"));
    assert!(!arrived_in(&events, "And the docs"));
    assert!(!arrived_in(&events, "Go on"), "the first message is not this one");
    assert!(!arrived_in(&events, " "), "files alone can't be told apart");
}
