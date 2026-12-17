use nexus_workbench::event::{Image, StoredEvent, WbEvent};
use serde_json::json;

use std::cell::Cell;
use std::time::Duration;

use super::{Setup, Try, arrived_in, carried_in, retried, setup_project, setup_try};

const LONG: Duration = Duration::from_secs(5);

/// Runs [`retried`] with `answer`, which gets the try's number from 1: what it answered, and how many tries it made.
fn run(most: Duration, ended: bool, answer: impl Fn(usize) -> Result<u8, Try>) -> (Result<u8, String>, usize) {
    let tries = Cell::new(0usize);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("runtime");
    let answered = runtime.block_on(retried(
        most,
        || ended,
        || {
            tries.set(tries.get() + 1);
            let next = answer(tries.get());
            async move { next }
        },
    ));
    (answered, tries.get())
}

#[test]
fn a_dropped_call_goes_again_until_it_answers() {
    let answer = |n| match n {
        1 | 2 => Err(Try::Again("Not connected to this machine yet.".into())),
        _ => Ok(7),
    };
    assert_eq!(run(LONG, false, answer), (Ok(7), 3));
}

#[test]
fn a_failed_setup_stops_at_once() {
    let answer = |_| Err(Try::Stop("no access".into()));
    assert_eq!(run(LONG, false, answer), (Err("no access".into()), 1));
}

#[test]
fn tries_end_with_the_last_error_once_the_wait_ends() {
    let answer = |_| Err(Try::Again("The machine's answer was lost.".into()));
    let (answered, tries) = run(Duration::from_millis(30), false, answer);
    assert_eq!(answered, Err("The machine's answer was lost.".into()));
    assert!(tries > 1, "it tried again before the wait ended: {tries}");
}

#[test]
fn an_ended_start_makes_no_call() {
    assert_eq!(run(LONG, true, |_| Ok(1)), (Err(super::super::ENDED.into()), 0));
}

#[test]
fn only_a_failed_setup_stops_the_wait() {
    assert_eq!(setup_try(Setup::Ready("p_1".into())), Ok("p_1".into()));
    assert_eq!(
        setup_try(Setup::Failed("no access".into())),
        Err(Try::Stop("no access".into()))
    );
    assert!(matches!(setup_try(Setup::Waits), Err(Try::Again(_))));
}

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
