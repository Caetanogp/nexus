use serde_json::json;

use super::*;
use crate::project_memory::fakes::{FAKE_INSTANCE, FakeCache, FakeGateway, error, note, ok, refused, replayed};

const NOW: u64 = 1_797_000_000;

/// A cache that pulled before, and the changes page each pull reads.
fn synced() -> FakeCache {
    FakeCache {
        cursor: Some("c1".into()),
        access: Some(true),
        generation: Some(1),
        ..FakeCache::default()
    }
}

fn caught_up(generation: u64) -> Sent {
    ok(json!({ "changes": [], "cursor": "c1", "hasMore": false, "generation": generation }))
}

fn pulls(gateway: &FakeGateway, generation: u64, times: usize) {
    FakeGateway::script(&gateway.changes, (0..times).map(|_| caught_up(generation)));
}

fn remember(text: &str) -> Value {
    json!({ "text": text, "operationId": uuid::Uuid::now_v7().to_string() })
}

fn text(answer: &Wrote) -> Value {
    let Wrote::Answer(answer) = answer else {
        panic!("an answer, not {answer:?}");
    };
    let mut text: Value = serde_json::from_str(answer["content"][0]["text"].as_str().expect("text")).expect("json");
    text["isError"] = answer["isError"].clone();
    text
}

async fn call(
    gateway: &FakeGateway,
    cache: &mut FakeCache,
    operations: &Operations,
    tool: &str,
    arguments: &Value,
) -> Wrote {
    let call = Call {
        project: "prj_1",
        thread: "t1",
        tool,
        arguments,
        now_secs: uuid_secs(arguments),
        fresh: true,
    };
    write(gateway, cache, operations, &call)
        .await
        .expect("no local failure")
}

/// The operation's own time, so `fresh` holds whatever the test clock says.
fn uuid_secs(arguments: &Value) -> u64 {
    arguments["operationId"]
        .as_str()
        .and_then(|id| uuid::Uuid::parse_str(id).ok())
        .and_then(|id| id.get_timestamp())
        .map_or(NOW, |stamp| stamp.to_unix().0)
}

#[tokio::test]
async fn a_save_is_acknowledged_only_after_gateway_commits_it() {
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    let arguments = remember("Deploys need the VPN");
    pulls(&gateway, 1, 1);
    let request = request::derive("remember", &arguments, "prj_1", 1, None, "test-instance").expect("a create");
    FakeGateway::script(
        &gateway.write,
        [ok(note(
            &request.note,
            1,
            "Deploys need the VPN",
            "Deploys need the VPN",
        ))],
    );
    let answer = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert_eq!(answer["message"], answers::SAVED);
    assert_eq!(
        (answer["scope"].as_str(), answer["isError"].as_bool()),
        (Some("project"), None)
    );
    assert_eq!(gateway.writes.lock().expect("writes").clone(), [request]);
}

#[tokio::test]
async fn every_saved_answer_names_its_version_or_says_to_recall_for_it() {
    // Gateway commits it: "saved", with the version an edit needs.
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    let arguments = remember("Committed");
    pulls(&gateway, 1, 1);
    let request = request::derive("remember", &arguments, "prj_1", 1, None, FAKE_INSTANCE).expect("a create");
    FakeGateway::script(&gateway.write, [ok(note(&request.note, 1, "Committed", "Committed"))]);
    let answer = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert_eq!(answer["message"], answers::SAVED);
    assert_eq!(answer["version"], request::version(1, 1, FAKE_INSTANCE, &request.note));

    // A retry commits after the cache can no longer be named: still "saved", and no version that names nothing.
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    let arguments = remember("Lost answer");
    pulls(&gateway, 1, 2);
    let request = request::derive("remember", &arguments, "prj_1", 1, None, FAKE_INSTANCE).expect("a create");
    FakeGateway::script(
        &gateway.write,
        [
            Err("connection reset".into()),
            ok(note(&request.note, 1, "Lost answer", "Lost answer")),
        ],
    );
    text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    cache.no_instance = true;
    let answer = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert_eq!(answer["message"], answers::SAVED);
    assert!(answer.get("version").is_none(), "{answer}");
    assert_eq!(answer["versionUnknown"], answers::RECALL_FOR_VERSION);
}

#[tokio::test]
async fn a_success_the_host_cannot_read_is_not_claimed_as_saved() {
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    let arguments = remember("Unreadable");
    pulls(&gateway, 1, 1);
    FakeGateway::script(&gateway.write, [ok(json!({ "unexpected": true }))]);
    let answer = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert_eq!(
        (answer["retryable"].as_bool(), &answer["operationId"]),
        (Some(true), &arguments["operationId"])
    );
    let record = operations
        .get(arguments["operationId"].as_str().expect("id"))
        .expect("read")
        .expect("recorded");
    assert_eq!(record.stage, Stage::Pending);
}

#[tokio::test]
async fn a_retry_names_the_same_change_and_its_refusal_after_a_lost_answer_settles_nothing() {
    for (refusal, message) in [
        (error(409, "project_memory_off"), answers::UNKNOWN_NOW),
        (error(403, "memory_write_forbidden"), answers::UNKNOWN_NOW),
        // The note's ID exists, but only Gateway's replay of this key proves this change made it.
        (
            refused(409, "note_exists", json!({ "revision": 1, "deleted": false })),
            answers::UNKNOWN_NOW,
        ),
    ] {
        let (gateway, operations, mut cache) =
            (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
        let arguments = remember("Lost answer");
        pulls(&gateway, 1, 3);
        FakeGateway::script(&gateway.write, [Err("connection reset".into()), refusal]);
        text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);

        // The same operationId with other words is another change: refused, and nothing is sent.
        let mut other = arguments.clone();
        other["text"] = json!("Other words");
        let answer = text(&call(&gateway, &mut cache, &operations, "remember", &other).await);
        assert_eq!(answer["message"], answers::OTHER_CHANGE);
        assert_eq!(gateway.called("write"), 1);

        // Memory went off, or writing was taken away, between the first send and the retry: the first send may
        // have committed.
        let retry = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
        assert_eq!(retry["message"], message);
    }
}

#[tokio::test]
async fn a_settled_write_is_not_answered_again_once_access_is_gone() {
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    let arguments = remember("Settled");
    pulls(&gateway, 1, 1);
    FakeGateway::script(&gateway.write, [ok(note("note_abcdefgh", 1, "S", "Settled"))]);
    text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    FakeGateway::script(&gateway.changes, [error(403, "memory_read_forbidden")]);
    assert_eq!(
        call(&gateway, &mut cache, &operations, "remember", &arguments).await,
        Wrote::Moved(State::Denied)
    );
}

#[tokio::test]
async fn a_reset_takes_every_recorded_text_before_the_snapshot_is_read() {
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    let arguments = remember("Purged secret");
    pulls(&gateway, 1, 1);
    FakeGateway::script(&gateway.write, [Err("connection reset".into())]);
    text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert!(!operations.texts().is_empty());

    // The retry's pull meets a reset, and the snapshot after it gets no answer.
    FakeGateway::script(
        &gateway.changes,
        [refused(410, "memory_reset_required", json!({ "reason": "purged" }))],
    );
    FakeGateway::script(&gateway.snapshot, [Err("timed out".into())]);
    text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert!(operations.texts().is_empty());
    assert_eq!(gateway.called("write"), 1);
}

#[tokio::test]
async fn a_transient_failure_is_not_claimed_as_saved_and_a_retry_sends_the_same_request() {
    for failure in [
        Err("timed out".to_string()),
        error(503, "unavailable"),
        error(401, "unauthorized"),
    ] {
        let (gateway, operations, mut cache) =
            (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
        let arguments = remember("Rotate the keys monthly");
        pulls(&gateway, 1, 3);
        FakeGateway::script(&gateway.write, [failure]);
        let first = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
        assert_eq!(first["isError"], true);
        assert_eq!(first["retryable"], true);
        assert_eq!(first["operationId"], arguments["operationId"]);
        assert!(!first["message"].as_str().expect("message").starts_with("Saved"));

        // Gateway committed the first send after all: the retry gets its replay.
        let id = gateway.writes.lock().expect("writes")[0].note.clone();
        FakeGateway::script(
            &gateway.write,
            [replayed(
                json!({ "id": id, "projectId": "prj_1", "revision": 1, "deleted": false }),
            )],
        );
        let retry = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
        assert_eq!(retry["message"], answers::SAVED);
        let writes = gateway.writes.lock().expect("writes").clone();
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0], writes[1], "the same key, note, generation and body");
    }
}

#[tokio::test]
async fn a_retry_of_a_settled_write_is_answered_by_gateways_replay_not_its_record() {
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    let arguments = remember("Pin the toolchain");
    pulls(&gateway, 1, 3);
    FakeGateway::script(&gateway.write, [Err("timed out".into())]);
    call(&gateway, &mut cache, &operations, "remember", &arguments).await;
    let id = gateway.writes.lock().expect("writes")[0].note.clone();
    FakeGateway::script(
        &gateway.write,
        [
            ok(note(&id, 1, "Pin", "Pin the toolchain")),
            // Write access went since: the stored "saved" is not repeated.
            error(403, "memory_write_forbidden"),
        ],
    );
    let saved = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert_eq!(saved["message"], answers::SAVED);
    let again = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert_ne!(again["message"], answers::SAVED);
    let writes = gateway.writes.lock().expect("writes").clone();
    assert_eq!((writes.len(), &writes[0]), (3, &writes[2]));

    // Another session's operation ID is not this one's to settle.
    let other = Call {
        project: "prj_1",
        thread: "t2",
        tool: "remember",
        arguments: &arguments,
        now_secs: uuid_secs(&arguments),
        fresh: true,
    };
    let answer = write(&gateway, &mut cache, &operations, &other)
        .await
        .expect("answered");
    assert_eq!(text(&answer)["message"], answers::NOT_THIS_SESSION);
}

#[tokio::test]
async fn a_reset_since_the_write_voids_it_and_it_is_never_sent_again() {
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    cache
        .notes
        .insert("note_old1".into(), note("note_old1", 1, "Old", "purged text"));
    let arguments = remember("Old generation");
    pulls(&gateway, 1, 1);
    FakeGateway::script(
        &gateway.write,
        [refused(409, "memory_generation_changed", json!({ "generation": 2 }))],
    );
    // The cache dropped its cursor with the old notes: the retry's pull reads a snapshot.
    FakeGateway::script(
        &gateway.snapshot,
        [ok(
            json!({ "notes": [], "cursor": "c1", "nextPageToken": null, "generation": 2 }),
        )],
    );
    pulls(&gateway, 2, 2);
    let first = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert_eq!(first["message"], answers::RESET);
    assert!(first["retryable"].is_null());
    assert!(cache.texts().is_empty(), "the old generation's text left the cache");
    let retry = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert_eq!(retry["message"], answers::VOID);
    assert_eq!(gateway.called("write"), 1);
    assert!(operations.texts().is_empty());
}

#[tokio::test]
async fn an_answer_that_proves_nothing_was_saved_says_so() {
    for (answer, message) in [
        (
            refused(412, "version_mismatch", json!({ "revision": 3 })),
            answers::CHANGED,
        ),
        (
            refused(409, "note_deleted", json!({ "revision": 4 })),
            answers::NOTE_GONE,
        ),
        (error(403, "memory_write_forbidden"), answers::READ_ONLY),
        (error(409, "project_memory_off"), answers::OFF),
        // A first send that meets its note's ID already there was not made by this call.
        (
            refused(409, "note_exists", json!({ "revision": 1, "deleted": false })),
            answers::NOTE_EXISTS,
        ),
    ] {
        let (gateway, operations, mut cache) =
            (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
        cache
            .notes
            .insert("note_abcdefgh".into(), note("note_abcdefgh", 2, "T", "old"));
        let edit = json!({ "id": "note_abcdefgh", "version": request::version(1, 2, FAKE_INSTANCE, "note_abcdefgh"), "text": "new", "operationId": uuid::Uuid::now_v7().to_string() });
        let arguments = if message == answers::NOTE_EXISTS {
            remember("again")
        } else {
            edit
        };
        let tool = if message == answers::NOTE_EXISTS {
            "remember"
        } else {
            "edit"
        };
        pulls(&gateway, 1, 2);
        FakeGateway::script(&gateway.write, [answer]);
        assert_eq!(
            text(&call(&gateway, &mut cache, &operations, tool, &arguments).await)["message"],
            message
        );
    }
}

#[tokio::test]
async fn lost_access_moves_the_project_and_no_answer_before_sending_records_nothing() {
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    FakeGateway::script(&gateway.changes, [error(403, "memory_read_forbidden")]);
    let arguments = remember("x");
    assert_eq!(
        call(&gateway, &mut cache, &operations, "remember", &arguments).await,
        Wrote::Moved(State::Denied)
    );

    // The pull before the write got no answer: nothing went out, so the same call later is a new change.
    let arguments = remember("y");
    let answer = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert_eq!(
        (answer["message"].as_str(), answer["retryable"].as_bool()),
        (Some(answers::UNREACHABLE), Some(true))
    );
    assert_eq!(gateway.called("write"), 0);
    assert!(
        operations
            .get(arguments["operationId"].as_str().expect("id"))
            .expect("read")
            .is_none()
    );
}

#[tokio::test]
async fn a_success_that_answers_another_change_is_not_saved() {
    let live = |id: &str, revision| ok(note(id, revision, "T", "t"));
    let gone = |id: &str| ok(json!({ "id": id, "revision": 3, "deletedAt": "2026-12-01T00:00:00Z" }));
    type Case = (&'static str, fn(&str) -> Value, Sent);
    let cases: [Case; 4] = [
        ("remember", |_| remember("x"), live("note_zzzzzzzz", 1)),
        ("forget", |_| forget(), live("note_abcdefgh", 3)),
        ("edit", |_| edit_of("note_abcdefgh"), gone("note_abcdefgh")),
        ("edit", |_| edit_of("note_abcdefgh"), live("note_abcdefgh", 2)),
    ];
    for (tool, arguments, answer) in cases {
        let (gateway, operations, mut cache) =
            (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
        cache
            .notes
            .insert("note_abcdefgh".into(), note("note_abcdefgh", 2, "T", "old"));
        let arguments = arguments(tool);
        pulls(&gateway, 1, 2);
        FakeGateway::script(&gateway.write, [answer]);
        let answer = text(&call(&gateway, &mut cache, &operations, tool, &arguments).await);
        assert_ne!(answer["message"], answers::SAVED, "{tool}");
        assert_eq!(answer["retryable"], true, "{tool}");
        assert_eq!(answer["operationId"], arguments["operationId"], "{tool}");
    }
}

fn edit_of(id: &str) -> Value {
    json!({ "id": id, "version": request::version(1, 2, FAKE_INSTANCE, id), "text": "new",
            "operationId": uuid::Uuid::now_v7().to_string() })
}

fn forget() -> Value {
    json!({ "id": "note_abcdefgh", "version": request::version(1, 2, FAKE_INSTANCE, "note_abcdefgh"),
            "operationId": uuid::Uuid::now_v7().to_string() })
}

#[tokio::test]
async fn a_retry_that_meets_a_passing_failure_can_still_be_settled_by_the_replay() {
    for passing in [
        error(503, "unavailable"),
        refused(409, "note_exists", json!({ "revision": 1 })),
    ] {
        let (gateway, operations, mut cache) =
            (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
        let arguments = remember("Keep the logs");
        pulls(&gateway, 1, 4);
        FakeGateway::script(&gateway.write, [Err("timed out".into())]);
        call(&gateway, &mut cache, &operations, "remember", &arguments).await;
        let id = gateway.writes.lock().expect("writes")[0].note.clone();
        FakeGateway::script(
            &gateway.write,
            [
                passing,
                replayed(json!({ "id": id, "projectId": "prj_1", "revision": 1, "deleted": false })),
            ],
        );
        let retry = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
        assert_ne!(retry["message"], answers::SAVED);
        assert_ne!(retry["message"], answers::NOTE_EXISTS);
        let again = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
        assert_eq!(again["message"], answers::SAVED);
    }
    // A 503 tells the agent how to retry.
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    let arguments = remember("Keep the logs");
    pulls(&gateway, 1, 2);
    FakeGateway::script(&gateway.write, [Err("timed out".into()), error(503, "unavailable")]);
    call(&gateway, &mut cache, &operations, "remember", &arguments).await;
    let retry = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert_eq!(
        (&retry["retryable"], &retry["operationId"]),
        (&json!(true), &arguments["operationId"])
    );
}

#[tokio::test]
async fn a_malformed_version_is_refused_before_anything_is_read_or_sent() {
    let good = request::version(1, 2, FAKE_INSTANCE, "note_abcdefgh");
    let tag = good.split('.').nth(2).expect("tag").to_string();
    let malformed = [
        format!("{good}x"),
        format!("1.2.{tag}.op"),
        format!("1.99999999999999999999.{tag}."),
        format!("1.-2.{tag}."),
        format!("1.2.{}.", tag.to_uppercase()),
        "1.2".to_string(),
    ];
    for tool in ["edit", "forget"] {
        for version in &malformed {
            let (gateway, operations, mut cache) =
                (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
            let mut arguments = if tool == "edit" {
                edit_of("note_abcdefgh")
            } else {
                forget()
            };
            arguments["version"] = json!(version);
            let answer = text(&call(&gateway, &mut cache, &operations, tool, &arguments).await);
            assert_eq!(answer["message"], request::BAD_VERSION, "{tool} {version}");
            assert_eq!(
                (
                    gateway.called("changes"),
                    gateway.called("snapshot"),
                    gateway.called("write")
                ),
                (0, 0, 0),
                "{tool} {version}"
            );
        }
    }
}

#[tokio::test]
async fn a_success_must_name_this_project_and_a_newer_revision() {
    let tombstone =
        |project: &str, revision| ok(json!({ "id": "note_abcdefgh", "projectId": project, "revision": revision }));
    let replay = |revision| {
        replayed(json!({ "id": "note_abcdefgh", "projectId": "prj_1", "revision": revision, "deleted": false }))
    };
    let cases = [
        ("forget", tombstone("prj_other", 3)),
        ("forget", tombstone("prj_1", 2)),
        ("edit", replay(2)),
        // Without its project, the answer is incomplete.
        (
            "edit",
            ok(json!({ "id": "note_abcdefgh", "revision": 3, "title": "T", "body": "b", "tags": [] })),
        ),
    ];
    for (tool, answer) in cases {
        let (gateway, operations, mut cache) =
            (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
        cache
            .notes
            .insert("note_abcdefgh".into(), note("note_abcdefgh", 2, "T", "old"));
        let arguments = if tool == "edit" {
            edit_of("note_abcdefgh")
        } else {
            forget()
        };
        pulls(&gateway, 1, 1);
        FakeGateway::script(&gateway.write, [answer]);
        let answer = text(&call(&gateway, &mut cache, &operations, tool, &arguments).await);
        assert_eq!(answer["retryable"], true, "{tool} {answer}");
    }
    // A create's first revision is 1: a note at revision 0 answers nothing.
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    let arguments = remember("x");
    pulls(&gateway, 1, 2);
    FakeGateway::script(&gateway.write, [Err("timed out".into())]);
    call(&gateway, &mut cache, &operations, "remember", &arguments).await;
    let id = gateway.writes.lock().expect("writes")[0].note.clone();
    FakeGateway::script(&gateway.write, [ok(note(&id, 0, "T", "x"))]);
    let retry = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert_eq!(retry["retryable"], true, "{retry}");
}

#[tokio::test]
async fn a_version_from_before_a_known_reset_is_refused_before_the_pull() {
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    // Gateway named generation 2 to this machine before.
    operations.void_before(2).expect("generation");
    for tool in ["edit", "forget"] {
        let arguments = if tool == "edit" {
            edit_of("note_abcdefgh")
        } else {
            forget()
        };
        let answer = text(&call(&gateway, &mut cache, &operations, tool, &arguments).await);
        assert_eq!(answer["message"], request::OLD_VERSION, "{tool}");
    }
    assert_eq!(
        (
            gateway.called("changes"),
            gateway.called("snapshot"),
            gateway.called("write")
        ),
        (0, 0, 0)
    );
}

#[tokio::test]
async fn a_delete_whose_answer_was_lost_still_replays_after_a_pull_saw_its_tombstone() {
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    cache
        .notes
        .insert("note_abcdefgh".into(), note("note_abcdefgh", 2, "T", "old"));
    let arguments = forget();
    FakeGateway::script(
        &gateway.changes,
        [
            caught_up(1),
            ok(
                json!({ "changes": [crate::project_memory::fakes::delete("note_abcdefgh", 3)], "cursor": "c2",
                       "hasMore": false, "generation": 1 }),
            ),
        ],
    );
    FakeGateway::script(
        &gateway.write,
        [
            Err("timed out".into()),
            replayed(json!({ "id": "note_abcdefgh", "projectId": "prj_1", "revision": 3, "deleted": true })),
        ],
    );
    call(&gateway, &mut cache, &operations, "forget", &arguments).await;
    let retry = text(&call(&gateway, &mut cache, &operations, "forget", &arguments).await);
    assert_eq!(retry["message"], answers::DELETED, "{retry}");
    let writes = gateway.writes.lock().expect("writes").clone();
    assert_eq!((writes.len(), &writes[0]), (2, &writes[1]));
}

#[tokio::test]
async fn a_retry_refused_with_412_says_the_note_changed_not_that_it_went() {
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    cache
        .notes
        .insert("note_abcdefgh".into(), note("note_abcdefgh", 2, "T", "old"));
    let arguments = edit_of("note_abcdefgh");
    pulls(&gateway, 1, 2);
    FakeGateway::script(
        &gateway.write,
        [
            Err("timed out".into()),
            refused(412, "version_mismatch", json!({ "revision": 3 })),
        ],
    );
    call(&gateway, &mut cache, &operations, "edit", &arguments).await;
    let retry = text(&call(&gateway, &mut cache, &operations, "edit", &arguments).await);
    assert_eq!(retry["message"], answers::CHANGED);
}

#[tokio::test]
async fn a_success_must_carry_the_contracts_fields_and_its_exact_revision() {
    let edit_cases = [
        // A replay without `deleted` (the shared reader would take it for false).
        replayed(json!({ "id": "note_abcdefgh", "projectId": "prj_1", "revision": 3 })),
        // An edit at If-Match 2 makes revision 3, not 4.
        ok(note("note_abcdefgh", 4, "T", "b")),
    ];
    for answer in edit_cases {
        let (gateway, operations, mut cache) =
            (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
        cache
            .notes
            .insert("note_abcdefgh".into(), note("note_abcdefgh", 2, "T", "old"));
        pulls(&gateway, 1, 1);
        FakeGateway::script(&gateway.write, [answer]);
        let answer = text(&call(&gateway, &mut cache, &operations, "edit", &edit_of("note_abcdefgh")).await);
        assert_eq!(answer["retryable"], true, "{answer}");
    }
    // A create makes revision 1, never 2.
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    let arguments = remember("x");
    pulls(&gateway, 1, 2);
    FakeGateway::script(&gateway.write, [Err("timed out".into())]);
    call(&gateway, &mut cache, &operations, "remember", &arguments).await;
    let id = gateway.writes.lock().expect("writes")[0].note.clone();
    FakeGateway::script(&gateway.write, [ok(note(&id, 2, "T", "x"))]);
    let retry = text(&call(&gateway, &mut cache, &operations, "remember", &arguments).await);
    assert_eq!(retry["retryable"], true, "{retry}");
}

#[tokio::test]
async fn a_reset_this_pull_learns_makes_the_version_old_before_the_note_is_read() {
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    cache
        .notes
        .insert("note_abcdefgh".into(), note("note_abcdefgh", 2, "T", "old"));
    pulls(&gateway, 2, 1);
    let answer = text(&call(&gateway, &mut cache, &operations, "edit", &edit_of("note_abcdefgh")).await);
    assert_eq!(answer["message"], request::OLD_VERSION);
    assert_eq!(cache.note_reads.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(gateway.called("write"), 0);
}

#[tokio::test]
async fn a_forgets_record_keeps_only_what_names_it() {
    let (gateway, operations, mut cache) = (FakeGateway::default(), Operations::in_memory().expect("open"), synced());
    cache.notes.insert(
        "note_abcdefgh".into(),
        note("note_abcdefgh", 2, "T", "the deleted text"),
    );
    let mut arguments = forget();
    arguments["text"] = json!("the deleted text");
    pulls(&gateway, 1, 2);
    FakeGateway::script(
        &gateway.write,
        [
            Err("timed out".into()),
            replayed(json!({ "id": "note_abcdefgh", "projectId": "prj_1", "revision": 3, "deleted": true })),
        ],
    );
    call(&gateway, &mut cache, &operations, "forget", &arguments).await;
    assert!(
        operations.texts().iter().all(|text| !text.contains("the deleted text")),
        "{:?}",
        operations.texts()
    );
    // The same call is still the same change.
    let retry = text(&call(&gateway, &mut cache, &operations, "forget", &arguments).await);
    assert_eq!(retry["message"], answers::DELETED, "{retry}");
}
