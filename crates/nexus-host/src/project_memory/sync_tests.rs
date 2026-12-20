use serde_json::json;

use super::*;
use crate::project_memory::fakes::{FakeCache, FakeGateway, delete, error, note, ok, upsert};

fn ops() -> Operations {
    Operations::in_memory().expect("open")
}

#[tokio::test]
async fn a_first_pull_reads_every_snapshot_page_then_the_changes_after_it() {
    let gateway = FakeGateway::default();
    FakeGateway::script(
        &gateway.snapshot,
        [
            ok(
                json!({"notes": [note("note_aaaa", 1, "A", "a")], "cursor": "c0", "nextPageToken": "p2", "generation": 1}),
            ),
            // A write after the view: the snapshot leaves b's new revision out, and the changes carry it.
            ok(
                json!({"notes": [note("note_bbbb", 1, "B", "b")], "cursor": "c0", "nextPageToken": null, "generation": 1}),
            ),
        ],
    );
    FakeGateway::script(
        &gateway.changes,
        [ok(
            json!({"changes": [upsert(note("note_bbbb", 2, "B", "b2")), delete("note_aaaa", 2)], "cursor": "c1", "hasMore": false, "generation": 1}),
        )],
    );
    let mut cache = FakeCache::default();
    let generation = pull(&gateway, "prj_1", &mut cache, &ops()).await.expect("pulled");
    assert_eq!(generation, 1);
    assert_eq!(cache.texts(), ["b2"]);
    assert_eq!(cache.cursor.as_deref(), Some("c1"));
    // Each page asked for the one before it named, and the changes came from the snapshot's view.
    let calls = gateway.calls.lock().expect("calls").clone();
    assert_eq!(
        calls,
        [
            ("snapshot", None),
            ("snapshot", Some("p2".into())),
            ("changes", Some("c0".into()))
        ]
    );
}

#[tokio::test]
async fn a_delete_from_another_device_leaves_the_cache_and_the_operation_records() {
    let gateway = FakeGateway::default();
    let operations = ops();
    let id = uuid::Uuid::now_v7().to_string();
    let arguments = json!({"text": "Secret", "operationId": id});
    let request =
        super::super::request::derive("remember", &arguments, "prj_1", 1, None, "test-instance").expect("a create");
    operations.begin(&id, "t1", &arguments, &request, 0).expect("recorded");

    let mut cache = FakeCache::default();
    cache
        .notes
        .insert(request.note.clone(), note(&request.note, 1, "Secret", "Secret"));
    cache.cursor = Some("c1".into());
    FakeGateway::script(
        &gateway.changes,
        [ok(
            json!({"changes": [delete(&request.note, 2)], "cursor": "c2", "hasMore": false, "generation": 1}),
        )],
    );
    pull(&gateway, "prj_1", &mut cache, &operations).await.expect("pulled");
    assert!(cache.notes.is_empty());
    assert!(
        operations.texts().is_empty(),
        "the deleted text is gone from the records too"
    );
}

#[tokio::test]
async fn a_delete_on_one_page_leaves_the_machine_even_when_the_next_page_fails() {
    let gateway = FakeGateway::default();
    let operations = ops();
    let id = uuid::Uuid::now_v7().to_string();
    let arguments = json!({"text": "Secret", "operationId": id});
    let request =
        super::super::request::derive("remember", &arguments, "prj_1", 1, None, "test-instance").expect("a create");
    operations.begin(&id, "t1", &arguments, &request, 0).expect("recorded");
    let mut cache = FakeCache::default();
    cache
        .notes
        .insert(request.note.clone(), note(&request.note, 1, "Secret", "Secret"));
    cache.cursor = Some("c1".into());
    FakeGateway::script(
        &gateway.changes,
        [
            ok(json!({"changes": [delete(&request.note, 2)], "cursor": "c2", "hasMore": true, "generation": 1})),
            Err("timed out".into()),
        ],
    );
    assert!(pull(&gateway, "prj_1", &mut cache, &operations).await.is_err());
    assert!(cache.notes.is_empty());
    assert!(operations.texts().is_empty());
    // The next pull starts after the page applied, not before it.
    assert_eq!(cache.cursor.as_deref(), Some("c2"));
}

#[tokio::test]
async fn a_delete_while_a_snapshot_catches_up_leaves_the_records_even_when_a_later_page_fails() {
    let gateway = FakeGateway::default();
    let operations = ops();
    let id = uuid::Uuid::now_v7().to_string();
    let arguments = json!({"text": "Secret", "operationId": id});
    let request =
        super::super::request::derive("remember", &arguments, "prj_1", 1, None, "test-instance").expect("a create");
    operations.begin(&id, "t1", &arguments, &request, 0).expect("recorded");
    // A replaced cache: no cursor, so the pull reads a snapshot, then the changes after it.
    let mut cache = FakeCache::default();
    FakeGateway::script(
        &gateway.snapshot,
        [ok(
            json!({"notes": [note(&request.note, 1, "Secret", "Secret")], "cursor": "c1", "nextPageToken": null, "generation": 1}),
        )],
    );
    FakeGateway::script(
        &gateway.changes,
        [
            ok(json!({"changes": [delete(&request.note, 2)], "cursor": "c2", "hasMore": true, "generation": 1})),
            Err("timed out".into()),
        ],
    );
    assert!(pull(&gateway, "prj_1", &mut cache, &operations).await.is_err());
    assert!(operations.texts().is_empty(), "the deleted text left the records");
    // The snapshot is still all or nothing.
    assert!(cache.notes.is_empty() && cache.cursor.is_none());
}

#[tokio::test]
async fn a_reset_reads_a_fresh_snapshot_and_drops_what_it_lacks() {
    let gateway = FakeGateway::default();
    let operations = ops();
    // A create whose answer was lost, then deleted elsewhere: the cache never held it.
    let id = uuid::Uuid::now_v7().to_string();
    let arguments = json!({"text": "Lost then deleted", "operationId": id});
    let request =
        super::super::request::derive("remember", &arguments, "prj_1", 1, None, "test-instance").expect("a create");
    operations.begin(&id, "t1", &arguments, &request, 0).expect("recorded");

    let mut cache = FakeCache::default();
    cache
        .notes
        .insert("note_old1".into(), note("note_old1", 1, "Old", "stale"));
    cache.cursor = Some("c-old".into());
    FakeGateway::script(&gateway.changes, [error(410, "memory_reset_required")]);
    FakeGateway::script(
        &gateway.snapshot,
        [ok(
            json!({"notes": [note("note_keep", 3, "Keep", "kept")], "cursor": "c5", "nextPageToken": null, "generation": 2}),
        )],
    );
    FakeGateway::script(
        &gateway.changes,
        [ok(
            json!({"changes": [], "cursor": "c5", "hasMore": false, "generation": 2}),
        )],
    );
    let generation = pull(&gateway, "prj_1", &mut cache, &operations).await.expect("pulled");
    assert_eq!(generation, 2);
    assert_eq!(cache.texts(), ["kept"]);
    assert!(operations.texts().is_empty());
}

#[tokio::test]
async fn a_reset_drops_the_held_notes_even_when_the_snapshot_fails() {
    let gateway = FakeGateway::default();
    let mut cache = FakeCache::default();
    cache
        .notes
        .insert("note_old1".into(), note("note_old1", 1, "Old", "maybe purged"));
    cache.cursor = Some("c-old".into());
    FakeGateway::script(&gateway.changes, [error(410, "memory_reset_required")]);
    // The snapshot gets no answer.
    assert!(matches!(
        pull(&gateway, "prj_1", &mut cache, &ops()).await,
        Err(Failed::Unanswered(_))
    ));
    assert!(cache.texts().is_empty() && cache.cursor.is_none());
}

#[tokio::test]
async fn a_change_that_does_not_read_stops_the_pull_and_its_text_stays_out_of_the_error() {
    let gateway = FakeGateway::default();
    let mut cache = FakeCache {
        cursor: Some("c1".into()),
        ..FakeCache::default()
    };
    // An upsert without a revision.
    FakeGateway::script(
        &gateway.changes,
        [ok(
            json!({"changes": [{"op": "upsert", "note": {"id": "note_aaaa", "title": "T", "body": "the secret text"}}], "cursor": "c2", "hasMore": false, "generation": 1}),
        )],
    );
    let failed = pull(&gateway, "prj_1", &mut cache, &ops()).await.expect_err("no pull");
    assert!(!format!("{failed:?}").contains("secret"));
    assert_eq!(cache.cursor.as_deref(), Some("c1"), "the cursor did not move past it");
}

#[tokio::test]
async fn lost_access_or_no_answer_publishes_nothing() {
    for (answer, expected) in [
        (error(403, "memory_read_forbidden"), Failed::Moved(State::Denied)),
        (error(404, "project_not_found"), Failed::Moved(State::Denied)),
        (error(409, "project_memory_off"), Failed::Moved(State::Off)),
        (
            error(503, "unavailable"),
            Failed::Unanswered("Gateway answered 503".into()),
        ),
        (Err("timed out".into()), Failed::Unanswered("timed out".into())),
    ] {
        let gateway = FakeGateway::default();
        let mut cache = FakeCache::default();
        cache
            .notes
            .insert("note_held".into(), note("note_held", 1, "Held", "held"));
        cache.cursor = Some("c1".into());
        FakeGateway::script(&gateway.changes, [answer]);
        let failed = pull(&gateway, "prj_1", &mut cache, &ops()).await.expect_err("no pull");
        assert_eq!(failed, expected);
        assert_eq!(cache.cursor.as_deref(), Some("c1"), "nothing moved");
    }
}

#[tokio::test]
async fn a_snapshot_that_never_ends_or_resets_midway_publishes_nothing() {
    let gateway = FakeGateway::default();
    FakeGateway::script(
        &gateway.snapshot,
        [
            ok(
                json!({"notes": [note("note_aaaa", 1, "A", "a")], "cursor": "c0", "nextPageToken": "p2", "generation": 1}),
            ),
            error(410, "memory_reset_required"),
        ],
    );
    let mut cache = FakeCache::default();
    assert!(matches!(
        pull(&gateway, "prj_1", &mut cache, &ops()).await,
        Err(Failed::Unanswered(_))
    ));
    assert!(cache.notes.is_empty() && cache.cursor.is_none());
}
