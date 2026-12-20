use super::*;
use serde_json::json;

#[test]
fn memory_paths_sit_under_their_project() {
    assert_eq!(memory("prj_1"), "/v1/projects/prj_1/memory");
    assert_eq!(snapshot("prj_1", None, None), "/v1/projects/prj_1/memory/snapshot");
    assert_eq!(
        snapshot("prj_1", Some(200), Some("t/1+")),
        "/v1/projects/prj_1/memory/snapshot?limit=200&pageToken=t%2F1%2B"
    );
    assert_eq!(
        changes("prj_1", "c=1", None),
        "/v1/projects/prj_1/memory/changes?cursor=c%3D1"
    );
    assert_eq!(note("prj_1", "n 1"), "/v1/projects/prj_1/memory/notes/n%201");
    assert_eq!(grant("prj_1", "bot_1"), "/v1/projects/prj_1/memory/grants/bot_1");
}

#[test]
fn a_grant_list_drops_entries_without_a_bot_and_keeps_zero_access() {
    let grants = read_grants(&json!({ "grants": [
        { "botId": "bot_1", "projectId": "prj_1", "read": true, "write": true, "grantedBy": "u1",
          "updatedAt": "2026-12-01T00:00:00Z" },
        { "botId": "bot_2", "projectId": "prj_1", "read": false, "write": false },
        { "projectId": "prj_1", "read": true },
        "not a grant"
    ]}));
    assert_eq!(grants.len(), 2);
    assert!(grants[0].read && grants[0].write);
    assert_eq!(grants[0].granted_by, "u1");
    assert!(!grants[1].read && !grants[1].write);
    assert!(read_grants(&json!([])).is_empty());
}

#[test]
fn a_revision_goes_out_as_a_strong_tag_and_reads_back() {
    assert_eq!(if_match(3), "\"3\"");
    assert_eq!(revision_of(&if_match(3)), Some(3));
    assert_eq!(revision_of("W/\"7\""), Some(7));
    assert_eq!(revision_of("\"abc\""), None);
}

/// The contract's sample entries read, with fields this client does not know; a change it cannot read fails its page,
/// so the cursor never moves past it.
#[test]
fn a_change_page_reads_the_contract_shape_and_refuses_what_it_cannot_read() {
    let page: ChangesPage = serde_json::from_value(json!({
        "changes": [
            {"op": "upsert", "note": {"id": "n1", "projectId": "prj_1", "revision": 3, "title": "Release",
                "body": "b", "tags": ["release"], "createdAt": "t0", "updatedAt": "t1",
                "createdBy": {"kind": "human", "userId": "usr_1"}, "updatedBy": {"kind": "bot", "userId": null,
                "botId": "bot_1", "runId": "brun_1"}, "later": true}},
            {"op": "delete", "tombstone": {"id": "n2", "projectId": "prj_1", "revision": 4, "deletedAt": "t2",
                "deletedBy": {"kind": "session", "userId": "usr_1", "sessionId": "cs_1"}}}
        ],
        "generation": 1, "cursor": "c2", "hasMore": false
    }))
    .expect("the contract's page reads");
    assert_eq!(page.cursor, "c2");
    let Change::Upsert { note } = &page.changes[0] else {
        panic!("an upsert")
    };
    assert_eq!(
        (
            note.revision,
            note.updated_by.as_ref().expect("a provenance").bot_id.as_deref()
        ),
        (3, Some("bot_1"))
    );
    assert!(matches!(&page.changes[1], Change::Delete { tombstone } if tombstone.revision == 4));

    for change in [
        json!({"op": "move", "note": {}}),
        json!({"op": "upsert", "note": {"id": "n1", "title": "t", "body": "b"}}),
    ] {
        let page = json!({"changes": [change], "generation": 1, "cursor": "c3", "hasMore": false});
        assert!(serde_json::from_value::<ChangesPage>(page).is_err());
    }
}

#[test]
fn a_memory_state_that_does_not_read_is_off_with_no_access() {
    let state = read_state(
        &json!({"projectId": "prj_1", "enabled": true, "generation": 2, "version": 5,
        "access": {"read": true, "write": true, "admin": false}, "caller": "human"}),
    );
    assert!(state.enabled && state.access.write && !state.access.admin);
    assert_eq!((state.generation, state.version), (2, 5));
    for answer in [json!("nope"), json!({"enabled": "yes"})] {
        let state = read_state(&answer);
        assert!(!state.enabled && !state.access.read);
    }
}

/// A replay carries no text, so it never reads as a note.
#[test]
fn a_write_answer_reads_as_a_note_a_tombstone_or_a_replay() {
    let note = json!({"id": "n1", "projectId": "prj_1", "revision": 1, "title": "t", "body": "b"});
    assert!(matches!(read_written(&note, false), Some(Written::Note(note)) if note.revision == 1));
    let tombstone = json!({"id": "n1", "projectId": "prj_1", "revision": 2, "deletedAt": "t"});
    assert!(matches!(read_written(&tombstone, false), Some(Written::Deleted(t)) if t.revision == 2));
    let replay = json!({"id": "n1", "projectId": "prj_1", "revision": 2, "deleted": true, "replayed": true});
    assert_eq!(
        read_written(&replay, false),
        Some(Written::Replayed(Replay {
            id: "n1".into(),
            project_id: "prj_1".into(),
            revision: 2,
            deleted: true
        }))
    );
    // The header alone marks a replay, even of a body that looks like a note.
    assert!(matches!(read_written(&note, true), Some(Written::Replayed(r)) if r.revision == 1));
    assert_eq!(read_written(&json!({"replayed": true}), false), None);
}

fn error(code: &str, details: Value) -> Value {
    json!({"error": {"type": "x", "code": code, "message": "m", "details": details}})
}

/// Only the unknown-path answers mean "not on here". A gone project and a gone note are 404s too, with their own
/// codes and their own handling.
#[test]
fn a_refusal_says_what_to_do_with_the_cache_and_the_outbox() {
    let none = Value::Null;
    assert_eq!(refusal(404, &error("not_found", none.clone())), Refusal::NotOn);
    assert_eq!(refusal(405, &error("method_not_allowed", none.clone())), Refusal::NotOn);
    assert_eq!(refusal(404, &json!("no json")), Refusal::NotOn);
    assert_eq!(
        refusal(404, &error("project_not_found", none.clone())),
        Refusal::ProjectGone
    );
    assert_eq!(
        refusal(404, &error("note_not_found", none.clone())),
        Refusal::NoteNotFound
    );
    assert_eq!(
        refusal(503, &error("project_memory_unavailable", none.clone())),
        Refusal::Unavailable
    );
    for code in ["memory_read_forbidden", "memory_project_scope"] {
        assert_eq!(refusal(403, &error(code, none.clone())), Refusal::ReadForbidden);
    }
    for code in ["memory_write_forbidden", "bot_read_only", "bots_policy_off"] {
        assert_eq!(refusal(403, &error(code, none.clone())), Refusal::WriteForbidden);
    }
    assert_eq!(
        refusal(409, &error("project_memory_off", none.clone())),
        Refusal::MemoryOff
    );
    assert_eq!(
        refusal(409, &error("note_exists", json!({"revision": 4, "deleted": true}))),
        Refusal::NoteExists {
            revision: Some(4),
            deleted: true
        }
    );
    assert_eq!(
        refusal(409, &error("note_deleted", json!({"revision": 5}))),
        Refusal::NoteDeleted { revision: Some(5) }
    );
    assert_eq!(
        refusal(412, &error("version_mismatch", json!({"revision": 6}))),
        Refusal::VersionMismatch { revision: Some(6) }
    );
    assert_eq!(
        refusal(409, &error("memory_generation_changed", json!({"generation": 2}))),
        Refusal::GenerationChanged { generation: Some(2) }
    );
    assert_eq!(
        refusal(428, &error("memory_generation_required", none.clone())),
        Refusal::GenerationChanged { generation: None }
    );
    assert_eq!(
        refusal(410, &error("memory_reset_required", json!({"reason": "purged"}))),
        Refusal::ResetRequired(ResetReason::Purged)
    );
    assert_eq!(
        refusal(410, &error("memory_reset_required", none.clone())),
        Refusal::ResetRequired(ResetReason::Other)
    );
    // A code on another status is not that refusal.
    assert_eq!(refusal(500, &error("project_memory_off", none.clone())), Refusal::Other);
    assert_eq!(refusal(428, &error("if_match_required", none)), Refusal::Other);
}
