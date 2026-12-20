use super::tests::{bodies, delete, draft, note, open, upsert};
use super::*;

#[test]
fn a_lost_response_is_retried_with_the_same_operation_across_a_restart() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    cache
        .apply_changes(generation, &[upsert("a", 3, "three")], "c1")
        .expect("seed");
    cache.edit("a", draft("four")).expect("edit");
    let sent = cache.claim_next().expect("claim");
    assert_eq!(sent.len(), 1);
    // The answer is lost and the app quits. An edit made meanwhile waits behind the one that is out, so the request
    // that may have committed is resent exactly.
    cache.edit("a", draft("five")).expect("a later edit");
    drop(cache);
    let mut cache = open(&dir);
    let again = cache.claim_next().expect("claim after restart");
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].op_id, sent[0].op_id);
    assert_eq!(again[0].draft, sent[0].draft);
    assert_eq!(again[0].base_revision, Some(3));
    assert_eq!(again[0].attempts, 2);
    // Gateway replays the first answer: a revision and no body (D42). The draft stands for the note.
    cache
        .settle(
            generation,
            &again[0].op_id,
            Outcome::Saved {
                revision: 4,
                note: None,
            },
        )
        .expect("settle");
    let view = cache.note("a").expect("read").expect("shown");
    assert_eq!(view.note.body, "five", "the later edit shows, pending");
    assert_eq!(view.state, SyncState::Pending);
    let next = cache.claim_next().expect("claim the later edit");
    assert_eq!(next.len(), 1);
    assert_eq!(
        next[0].base_revision,
        Some(4),
        "the later edit goes on from the replayed revision"
    );
    assert_ne!(next[0].op_id, sent[0].op_id);
}

#[test]
fn a_desktop_delete_wins_and_a_rejected_draft_is_kept() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    cache
        .apply_changes(generation, &[upsert("shared", 2, "v2"), upsert("mine", 1, "m1")], "c1")
        .expect("seed");

    // Desktop deletes: the note hides at once, and the delete names the revision it read.
    cache.delete("shared").expect("delete");
    assert!(cache.note("shared").expect("read").is_none());
    let sent = cache.claim_next().expect("claim");
    assert_eq!(sent[0].kind, OpKind::Delete);
    assert_eq!(sent[0].base_revision, Some(2));
    cache
        .settle(generation, &sent[0].op_id, Outcome::Deleted { revision: 3 })
        .expect("settle");
    // Mobile's offline edit was made on revision 2; an upsert of it that reaches the feed late changes nothing.
    cache
        .apply_changes(generation, &[upsert("shared", 3, "mobile edit")], "c2")
        .expect("late upsert");
    assert!(cache.note("shared").expect("read").is_none(), "the note stays deleted");

    // The other way round: Desktop edits offline while another device deletes.
    cache.edit("mine", draft("my offline edit")).expect("edit");
    cache
        .apply_changes(generation, &[delete("mine", 2)], "c3")
        .expect("remote delete");
    assert!(
        cache.note("mine").expect("read").is_none(),
        "the delete wins in the view"
    );
    let sent = cache.claim_next().expect("claim");
    cache
        .settle(
            generation,
            &sent[0].op_id,
            Outcome::Conflict {
                revision: Some(2),
                deleted: true,
            },
        )
        .expect("settle the refusal");
    let review = cache.review().expect("review");
    assert_eq!(review.len(), 1);
    assert_eq!(
        review[0].draft.as_ref().map(|draft| draft.body.as_str()),
        Some("my offline edit")
    );
    assert!(
        cache.claim_next().expect("claim").is_empty(),
        "the draft is not sent again by itself"
    );
    // Keeping the draft makes a new note: an edit never brings a deleted note back.
    let kept = cache.keep_mine(&review[0].op_id).expect("keep").expect("kept");
    assert_eq!(kept.kind, OpKind::Create);
    assert_ne!(kept.note_id, "mine");
}

#[test]
fn a_queued_delete_of_a_note_made_here_cancels_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let made = cache.create(draft("draft")).expect("create");
    assert_eq!(cache.delete(&made.note_id).expect("delete"), None);
    assert!(bodies(&cache).is_empty());
    assert_eq!(cache.pending().expect("pending"), 0);
}

#[test]
fn an_operation_older_than_the_send_window_is_never_sent() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir).with_clock(|| 10);
    let made = cache.create(draft("old")).expect("create");
    drop(cache);
    let mut cache = open(&dir).with_clock(|| 10 + outbox::SEND_WINDOW_SECS + 1);
    assert!(cache.claim_next().expect("claim").is_empty());
    let review = cache.review().expect("review");
    assert_eq!(review[0].state, OpState::Expired);
    // "Save again" is a fresh action: a new operation ID, sent from now.
    let again = cache.keep_mine(&made.op_id).expect("save again").expect("kept");
    assert_ne!(again.op_id, made.op_id);
    assert_eq!(cache.claim_next().expect("claim")[0].op_id, again.op_id);
}

#[test]
fn a_retried_copy_makes_no_second_note() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    let id = stable_id(&["import", "local-1"]);
    let first = cache.create_with_ids(&id, &id, draft("copied")).expect("copy");
    assert!(first.is_some());
    assert!(
        cache
            .create_with_ids(&id, &id, draft("copied"))
            .expect("copy again")
            .is_none()
    );
    let sent = cache.claim_next().expect("claim");
    cache
        .settle(
            generation,
            &sent[0].op_id,
            Outcome::Saved {
                revision: 1,
                note: Some(Box::new(note(&id, 1, "copied"))),
            },
        )
        .expect("settle");
    assert!(
        cache
            .create_with_ids(&id, &id, draft("copied"))
            .expect("copy later")
            .is_none()
    );
    assert_eq!(bodies(&cache).len(), 1);
}

#[test]
fn a_late_answer_after_a_purge_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    let made = cache.create(draft("draft")).expect("create");
    cache.claim_next().expect("claim");
    cache.purge_notes().expect("purge");
    let late = cache.settle(
        generation,
        &made.op_id,
        Outcome::Saved {
            revision: 1,
            note: Some(Box::new(note(&made.note_id, 1, "draft"))),
        },
    );
    assert!(late.is_err());
    assert_eq!(cache.pending().expect("pending"), 1, "the outbox is held, not lost");
}

#[test]
fn a_create_from_before_a_purge_is_void_after_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    cache.observe_memory_generation(1).expect("first sync");
    let made = cache.create(draft("before the purge")).expect("create");
    let sent = cache.claim_next().expect("claim");
    assert_eq!(sent[0].memory_generation, Some(1), "sent as Nexus-Memory-Generation: 1");
    // The answer is lost. An admin purges the project's notes and turns memory on again: Gateway's next answer (410
    // purged, then a snapshot) carries generation 2.
    cache.reset().expect("reset");
    assert_eq!(cache.observe_memory_generation(2).expect("observe"), 1);
    let generation = cache.generation().expect("generation");
    cache
        .apply_snapshot_page(generation, &[], "h2", true, true)
        .expect("empty snapshot");
    cache.finish_catch_up(generation).expect("catch up");
    assert!(cache.claim_next().expect("claim").is_empty(), "never resent");
    assert!(bodies(&cache).is_empty(), "no note");
    let review = cache.review().expect("review");
    assert_eq!(review[0].op_id, made.op_id);
    assert_eq!(review[0].state, OpState::Refused(outbox::GENERATION_CHANGED.into()));
    // A note made now belongs to the new generation.
    assert_eq!(cache.create(draft("after")).expect("create").memory_generation, Some(2));
}

#[test]
fn a_relayed_write_delivered_twice_queues_once_even_after_it_was_answered() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    cache
        .apply_changes(generation, &[upsert("a", 1, "one")], "c1")
        .expect("seed");
    let op = stable_id(&["relay", "machine", "session", "edit", "a two"]);
    assert!(cache.edit_as("a", &op, draft("two")).expect("relay").is_some());
    assert!(cache.edit_as("a", &op, draft("two")).expect("again").is_none());
    let sent = cache.claim_next().expect("claim");
    assert_eq!(sent[0].op_id, op);
    cache
        .settle(
            generation,
            &op,
            Outcome::Saved {
                revision: 2,
                note: None,
            },
        )
        .expect("settle");
    drop(cache);
    let mut cache = open(&dir);
    assert!(cache.edit_as("a", &op, draft("two")).expect("after restart").is_none());
    assert!(cache.delete_as("a", &op).expect("same id, other kind").is_none());
    assert_eq!(cache.pending().expect("pending"), 0);
}

#[test]
fn dropping_a_refused_edit_sends_the_ones_after_it_to_review() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    cache
        .apply_changes(generation, &[upsert("a", 1, "one")], "c1")
        .expect("seed");
    let first = cache.edit("a", draft("mine")).expect("edit");
    cache.claim_next().expect("claim");
    cache.edit("a", draft("mine, again")).expect("a later edit");
    cache
        .settle(
            generation,
            &first.op_id,
            Outcome::Conflict {
                revision: Some(2),
                deleted: false,
            },
        )
        .expect("someone else edited");
    assert!(cache.claim_next().expect("claim").is_empty(), "the later edit waits");
    cache.discard(&first.op_id).expect("discard");
    // Revision 1 is all the cache holds; the later edit was written on top of the dropped one.
    assert!(cache.claim_next().expect("claim").is_empty());
    let review = cache.review().expect("review");
    assert_eq!(review.len(), 1);
    assert_eq!(
        review[0].draft.as_ref().map(|draft| draft.body.as_str()),
        Some("mine, again")
    );
}

#[test]
fn an_edit_sends_the_revision_its_editor_showed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    cache
        .apply_changes(generation, &[upsert("a", 1, "one")], "c1")
        .expect("seed");
    // The editor opens on revision 1; the feed brings revision 2 while it is open.
    let seen = cache.note("a").expect("read").expect("shown").note.revision;
    cache
        .apply_changes(generation, &[upsert("a", 2, "theirs")], "c2")
        .expect("feed");
    let op = cache.edit_seen("a", seen, draft("mine")).expect("save");
    assert_eq!(
        op.base_revision,
        Some(1),
        "never the newer revision the person did not see"
    );
    let sent = cache.claim_next().expect("claim");
    // Gateway answers 412 version_mismatch: the draft waits for review, revision 2 stays.
    cache
        .settle(
            generation,
            &sent[0].op_id,
            Outcome::Conflict {
                revision: Some(2),
                deleted: false,
            },
        )
        .expect("settle");
    let view = cache.note("a").expect("read").expect("shown");
    assert_eq!((view.note.body.as_str(), view.state), ("theirs", SyncState::Review));
    assert_eq!(
        cache.review().expect("review")[0]
            .draft
            .as_ref()
            .map(|draft| draft.body.as_str()),
        Some("mine")
    );
}

#[test]
fn a_replayed_answer_settles_without_making_up_a_note() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    let made = cache.create(draft("mine")).expect("create");
    let sent = cache.claim_next().expect("claim");
    cache
        .settle(
            generation,
            &sent[0].op_id,
            Outcome::Saved {
                revision: 1,
                note: None,
            },
        )
        .expect("settle");
    assert_eq!(cache.pending().expect("pending"), 0);
    assert!(
        cache.note(&made.note_id).expect("read").is_none(),
        "the feed brings Gateway's note"
    );
    cache
        .apply_changes(generation, &[upsert(&made.note_id, 1, "mine")], "c1")
        .expect("feed");
    assert!(cache.note(&made.note_id).expect("read").is_some());
}
