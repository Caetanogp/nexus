use serde_json::json;

use super::*;
use crate::project_memory::request::derive;

const NOW: u64 = 2_000_000_000;

fn recorded(operations: &Operations, text: &str, generation: u64) -> (String, WriteRequest) {
    let id = uuid::Uuid::now_v7().to_string();
    let arguments = json!({"text": text, "operationId": id});
    let request = derive("remember", &arguments, "prj_1", generation, None, "test-instance").expect("a create");
    operations
        .begin(&id, "t1", &arguments, &request, NOW)
        .expect("recorded");
    (id, request)
}

#[test]
fn a_retry_reads_the_exact_request_after_a_restart() {
    let tmp = tempfile::tempdir().expect("a folder");
    let path = tmp.path().join("operations.sqlite");
    let (id, request) = recorded(&Operations::open(&path).expect("open"), "Use the VPN", 1);
    let again = Operations::open(&path).expect("open again");
    let found = again.get(&id).expect("read").expect("recorded");
    assert_eq!(found.request, Some(request));
    assert_eq!(found.stage, Stage::Pending);
    assert_eq!(found.thread, "t1");

    // A second begin keeps the first record.
    let other = derive(
        "remember",
        &json!({"text": "Other", "operationId": id}),
        "prj_1",
        1,
        None,
        "test-instance",
    )
    .expect("a create");
    again.begin(&id, "t1", &json!({}), &other, NOW).expect("ignored");
    assert_eq!(
        again.get(&id).expect("read").expect("kept").request.expect("text").body,
        found.request.expect("text").body
    );

    again
        .settle(&id, Stage::Confirmed, &json!({"saved": true}))
        .expect("settled");
    let settled = again.get(&id).expect("read").expect("kept");
    assert_eq!(
        (settled.stage, settled.answer),
        (Stage::Confirmed, Some(json!({"saved": true})))
    );
}

#[test]
fn a_delete_or_a_snapshot_without_the_note_leaves_no_text_but_keeps_the_record() {
    let operations = Operations::in_memory().expect("open");
    let (deleted, deleted_request) = recorded(&operations, "Secret A", 1);
    let (never_cached, _) = recorded(&operations, "Secret B", 1);
    let (live, live_request) = recorded(&operations, "Kept C", 1);

    operations
        .forget_notes([deleted_request.note.as_str()])
        .expect("forgot");
    let gone = operations.get(&deleted).expect("read").expect("metadata stays");
    assert_eq!((gone.arguments, gone.request, gone.answer), (None, None, None));

    // A reset snapshot: only C is live. B was never in the cache, and its text goes too.
    operations.keep_only([live_request.note.as_str()]).expect("kept");
    assert!(
        operations
            .get(&never_cached)
            .expect("read")
            .expect("metadata")
            .request
            .is_none()
    );
    assert!(operations.get(&live).expect("read").expect("live").request.is_some());
    let texts = operations.texts().join(" ");
    assert!(!texts.contains("Secret"), "{texts}");
}

#[test]
fn a_new_generation_voids_older_writes_and_a_purge_keeps_only_metadata() {
    let operations = Operations::in_memory().expect("open");
    let (old, _) = recorded(&operations, "Before the purge", 1);
    let (new, _) = recorded(&operations, "After", 2);
    operations.void_before(2).expect("voided");
    let voided = operations.get(&old).expect("read").expect("metadata");
    assert_eq!((voided.stage, voided.request), (Stage::Void, None));
    assert_eq!(operations.get(&new).expect("read").expect("kept").stage, Stage::Pending);

    operations.purge_text().expect("purged");
    assert!(operations.texts().is_empty());
    // The record still says this operation went to Gateway: its retry never takes today's path.
    assert!(operations.get(&new).expect("read").is_some());
}

#[test]
fn cleared_text_leaves_the_file_on_disk() {
    let tmp = tempfile::tempdir().expect("a folder");
    let path = tmp.path().join("operations.sqlite");
    let operations = Operations::open(&path).expect("open");
    let (_, deleted) = recorded(&operations, "Deleted-note-marker", 1);
    recorded(&operations, "Purged-note-marker", 1);
    operations.forget_notes([deleted.note.as_str()]).expect("forgot");
    operations.purge_text().expect("purged");
    drop(operations);
    let bytes = std::fs::read(&path).expect("the file");
    for marker in ["Deleted-note-marker", "Purged-note-marker"] {
        assert!(
            !bytes.windows(marker.len()).any(|window| window == marker.as_bytes()),
            "{marker} is still in the file"
        );
    }
}

#[test]
fn records_go_after_the_retry_window() {
    let operations = Operations::in_memory().expect("open");
    let (id, _) = recorded(&operations, "x", 1);
    operations.prune(NOW + RETRY_DAYS * 86_400).expect("pruned");
    assert!(operations.get(&id).expect("read").is_some());
    operations.prune(NOW + RETRY_DAYS * 86_400 + 1).expect("pruned");
    assert!(operations.get(&id).expect("read").is_none());
}
