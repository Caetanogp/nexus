use super::tests::{bodies, delete, draft, feed, note, open, synced, upsert};
use super::*;

fn saved(revision: i64) -> Outcome {
    Outcome::Saved { revision, note: None }
}

fn queued(kept: Kept) -> Option<Op> {
    match kept {
        Kept::Queued(op) => Some(*op),
        _ => None,
    }
}

fn seen(cache: &ProjectCache, id: &str) -> Seen {
    cache.note(id).expect("read").expect("shown").seen
}

#[test]
fn a_lost_response_is_retried_with_the_same_request_across_a_restart() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 3, "three")]);
    cache.edit("a", draft("four")).expect("edit");
    let sent = cache.claim_next().expect("claim");
    assert_eq!(sent.len(), 1);
    let request = sent[0].request.clone().expect("fixed at the first send");
    assert_eq!((request.if_match, request.memory_generation), (Some(3), 1));
    // The answer is lost and the app quits. An edit made meanwhile waits behind the one that is out, so the request
    // that may have committed is resent exactly: same ID, same bytes.
    cache.edit("a", draft("five")).expect("a later edit");
    drop(cache);
    let mut cache = open(&dir);
    let again = cache.claim_next().expect("claim after restart");
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].op_id, sent[0].op_id);
    assert_eq!(again[0].request, Some(request));
    assert_eq!(again[0].attempts, 2);
    // Gateway replays the first answer: a revision and no body (D42). The later edit shows, pending.
    let generation = cache.generation().expect("generation");
    cache.settle(generation, &again[0].op_id, saved(4)).expect("settle");
    let view = cache.note("a").expect("read").expect("shown");
    assert_eq!((view.note.body.as_str(), view.state), ("five", SyncState::Pending));
    let next = cache.claim_next().expect("claim the later edit");
    assert_eq!(next[0].base_revision, Some(4), "it goes on from the replayed revision");
    assert_ne!(next[0].op_id, sent[0].op_id);
}

#[test]
fn a_desktop_delete_wins_and_a_rejected_draft_is_kept() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    feed(&mut cache, &[upsert("shared", 2, "v2"), upsert("mine", 1, "m1")]);

    // Desktop deletes: the note hides at once, and the delete names the revision it read.
    cache.delete("shared").expect("delete");
    assert!(cache.note("shared").expect("read").is_none());
    let sent = cache.claim_next().expect("claim");
    assert_eq!((sent[0].kind, sent[0].base_revision), (OpKind::Delete, Some(2)));
    cache
        .settle(generation, &sent[0].op_id, Outcome::Deleted { revision: 3 })
        .expect("settle");
    // Mobile's offline edit was made on revision 2; an upsert of it that reaches the feed late changes nothing.
    feed(&mut cache, &[upsert("shared", 3, "mobile edit")]);
    assert!(cache.note("shared").expect("read").is_none(), "the note stays deleted");

    // The other way round: Desktop edits offline while another device deletes.
    cache.edit("mine", draft("my offline edit")).expect("edit");
    feed(&mut cache, &[delete("mine", 2)]);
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
        "not sent again by itself"
    );
    // An edit never brings a deleted note back: the person saves the draft as a new note.
    assert_eq!(cache.keep_mine(&review[0].op_id, None).expect("keep"), Kept::NoteGone);
    let kept = cache
        .save_as_new(&review[0].op_id)
        .expect("save as new")
        .expect("saved");
    assert_eq!(kept.kind, OpKind::Create);
    assert_ne!(kept.note_id, "mine");
}

/// A create whose answer was lost, then deleted on another device: the retry's refusal leaves no note and keeps the
/// draft for review.
#[test]
fn a_lost_create_deleted_elsewhere_ends_in_review_with_no_note() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    let made = cache.create(draft("mine")).expect("create");
    cache.claim_next().expect("claim");
    // The create committed, the answer was lost, and someone deleted the note: the feed brings both.
    feed(
        &mut cache,
        &[upsert(&made.note_id, 1, "mine"), delete(&made.note_id, 2)],
    );
    assert!(
        bodies(&cache).is_empty(),
        "the pending draft does not show over a deleted note"
    );
    // The retry gets 409 note_deleted.
    let retry = cache.claim_next().expect("claim");
    cache
        .settle(
            generation,
            &retry[0].op_id,
            Outcome::Conflict {
                revision: Some(2),
                deleted: true,
            },
        )
        .expect("settle");
    assert!(bodies(&cache).is_empty());
    assert!(cache.claim_next().expect("claim").is_empty());
    assert_eq!(cache.review().expect("review")[0].op_id, made.op_id);
}

/// `note_exists`, not deleted: an earlier send committed and the note may have moved on, so edits written on top of
/// the draft wait for the person.
#[test]
fn a_create_that_had_committed_sends_the_edits_on_it_to_review() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    let made = cache.create(draft("mine")).expect("create");
    cache.claim_next().expect("claim");
    cache.edit(&made.note_id, draft("mine, more")).expect("edit");
    cache
        .settle(
            generation,
            &made.op_id,
            Outcome::Exists {
                revision: 3,
                deleted: false,
            },
        )
        .expect("settle");
    assert!(cache.claim_next().expect("claim").is_empty());
    let review = cache.review().expect("review");
    assert_eq!(
        (review.len(), review[0].state.clone()),
        (
            1,
            OpState::Conflict {
                revision: Some(3),
                deleted: false
            }
        )
    );
}

#[test]
fn a_queued_delete_of_a_note_made_here_cancels_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let made = cache.create(draft("draft")).expect("create");
    assert_eq!(cache.delete(&made.note_id).expect("delete"), None);
    assert!(bodies(&cache).is_empty());
    assert_eq!(cache.pending().expect("pending"), 0);
}

#[test]
fn an_operation_older_than_the_send_window_is_never_sent() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir).with_clock(|| 10);
    let made = cache.create(draft("old")).expect("create");
    drop(cache);
    let mut cache = open(&dir).with_clock(|| 10 + outbox::SEND_WINDOW_SECS + 1);
    assert!(cache.claim_next().expect("claim").is_empty());
    assert_eq!(cache.review().expect("review")[0].state, OpState::Expired);
    // "Save again" is a fresh action: a new operation ID, sent from now.
    let again = queued(cache.keep_mine(&made.op_id, None).expect("save again")).expect("kept");
    assert_ne!(again.op_id, made.op_id);
    assert_eq!(cache.claim_next().expect("claim")[0].op_id, again.op_id);
}

#[test]
fn a_retried_copy_makes_no_second_note() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    let id = stable_id(&["import", "local-1"]);
    assert!(
        cache
            .create_with_ids(&id, &id, draft("copied"))
            .expect("copy")
            .is_some()
    );
    assert!(
        cache
            .create_with_ids(&id, &id, draft("copied"))
            .expect("again")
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
            .expect("later")
            .is_none()
    );
    assert_eq!(bodies(&cache).len(), 1);
}

#[test]
fn a_late_answer_after_a_purge_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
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

/// D56: a lost create answer, a purge, memory on again: the old create never makes a note.
#[test]
fn a_create_from_before_a_purge_is_void_after_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let made = cache.create(draft("before the purge")).expect("create");
    let sent = cache.claim_next().expect("claim");
    assert_eq!(
        sent[0].request.as_ref().map(|request| request.memory_generation),
        Some(1)
    );
    // The answer is lost. An admin purges the project's notes and turns memory on again: Gateway's next answer
    // carries generation 2.
    assert_eq!(cache.observe_memory_generation(2).expect("observe"), 1);
    let generation = cache.generation().expect("generation");
    cache
        .apply_snapshot_then_changes(generation, &[], &[], "g2")
        .expect("empty snapshot");
    assert!(cache.claim_next().expect("claim").is_empty(), "never resent");
    assert!(bodies(&cache).is_empty(), "no note");
    let review = cache.review().expect("review");
    assert_eq!(review[0].op_id, made.op_id);
    assert_eq!(review[0].state, OpState::Refused(GENERATION_CHANGED.into()));
    assert_eq!(cache.create(draft("after")).expect("create").memory_generation, Some(2));
}

/// (a): an editor opened before a purge saves to review, even when the ID and revision it showed exist again.
#[test]
fn a_save_from_an_editor_opened_before_a_purge_goes_to_review() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 1, "before")]);
    let seen = seen(&cache, "a");
    cache.observe_memory_generation(2).expect("purged");
    let generation = cache.generation().expect("generation");
    cache
        .apply_snapshot_then_changes(generation, &[note("a", 1, "another note")], &[], "g2")
        .expect("snapshot");
    let op = cache.edit_seen("a", &seen, draft("mine")).expect("save");
    assert_eq!(op.state, OpState::Refused(GENERATION_CHANGED.into()));
    assert!(cache.claim_next().expect("claim").is_empty());
}

/// (b): an editor that showed Gateway's version never replaces an unsent edit made since; one opened on that edit
/// carries on from it.
#[test]
fn a_save_joins_a_queued_edit_only_when_its_editor_showed_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 1, "one")]);
    let gateway = seen(&cache, "a");
    cache.edit("a", draft("agent's edit")).expect("an agent edits");
    let late = cache.edit_seen("a", &gateway, draft("person's edit")).expect("save");
    assert!(matches!(late.state, OpState::Conflict { deleted: false, .. }));
    let body = |cache: &ProjectCache| cache.note("a").expect("read").expect("shown").note.body;
    assert_eq!(body(&cache), "agent's edit");

    let on_top = seen(&cache, "a");
    cache
        .edit_seen("a", &on_top, draft("agent's edit, fixed"))
        .expect("save");
    assert_eq!(body(&cache), "agent's edit, fixed");
    assert_eq!(cache.pending().expect("pending"), 1, "it took the queued edit's place");
    // A second editor that showed the first draft, not the one that replaced it, waits for review.
    let stale = cache.edit_seen("a", &on_top, draft("another")).expect("save");
    assert!(matches!(stale.state, OpState::Conflict { .. }));
    assert_eq!(body(&cache), "agent's edit, fixed");
}

/// Round 4 (2): the note is deleted while an editor is open; its save keeps the text for review.
#[test]
fn a_save_after_the_note_was_deleted_elsewhere_keeps_the_draft() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 1, "one")]);
    let open_editor = seen(&cache, "a");
    feed(&mut cache, &[delete("a", 2)]);
    let op = cache.edit_seen("a", &open_editor, draft("mine")).expect("save");
    assert_eq!(
        op.state,
        OpState::Conflict {
            revision: Some(2),
            deleted: true
        }
    );
    assert!(cache.note("a").expect("read").is_none());
    let review = cache.review().expect("review");
    assert_eq!(review[0].draft.as_ref().map(|draft| draft.body.as_str()), Some("mine"));
    // It is saved as a new note.
    assert_eq!(cache.keep_mine(&op.op_id, None).expect("keep"), Kept::NoteGone);
    let kept = cache.save_as_new(&op.op_id).expect("save as new").expect("saved");
    assert_eq!(kept.kind, OpKind::Create);
}

/// Round 4 (3): an edit waiting for one that is out is released by that one's answer, whatever went to review
/// between them.
#[test]
fn an_edit_waits_for_its_own_predecessor_past_a_review() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    feed(&mut cache, &[upsert("a", 1, "one")]);
    let gateway = seen(&cache, "a");
    let first = cache.edit("a", draft("A")).expect("A");
    cache.claim_next().expect("A goes out");
    let late = cache.edit_seen("a", &gateway, draft("B")).expect("B");
    assert!(matches!(late.state, OpState::Conflict { .. }));
    let third = cache.edit("a", draft("C")).expect("C");
    cache.settle(generation, &first.op_id, saved(2)).expect("A saved");
    let next = cache.claim_next().expect("claim");
    assert_eq!(next.len(), 1);
    assert_eq!(
        (next[0].op_id.as_str(), next[0].base_revision),
        (third.op_id.as_str(), Some(2))
    );
}

/// Round 4 (1): keeping a draft from review never overwrites what changed since, nor a note that took its ID after a
/// purge.
#[test]
fn keeping_a_draft_bases_it_on_what_review_showed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    feed(&mut cache, &[upsert("a", 1, "one"), upsert("b", 1, "b one")]);
    let op = cache.edit("a", draft("mine")).expect("edit");
    let sent = cache.claim_next().expect("claim");
    cache
        .settle(
            generation,
            &sent[0].op_id,
            Outcome::Conflict {
                revision: Some(2),
                deleted: false,
            },
        )
        .expect("412");
    // Review shows revision 2; revision 3 arrives before the person keeps the draft.
    feed(&mut cache, &[upsert("a", 2, "theirs"), upsert("a", 3, "theirs, again")]);
    let kept = queued(cache.keep_mine(&op.op_id, Some(2)).expect("keep")).expect("kept");
    assert_eq!(kept.base_revision, Some(2), "a change made since still conflicts");

    // Before a purge: a delete has nothing left to delete; an edit becomes a new note.
    let gone = cache.delete("b").expect("delete").expect("queued");
    let edit = cache.edit("a", draft("mine, again")).expect("edit");
    cache.observe_memory_generation(2).expect("purged");
    let generation = cache.generation().expect("generation");
    cache
        .apply_snapshot_then_changes(
            generation,
            &[note("a", 1, "another a"), note("b", 1, "another b")],
            &[],
            "g2",
        )
        .expect("snapshot");
    assert_eq!(cache.keep_mine(&gone.op_id, None).expect("keep"), Kept::Purged);
    assert!(cache.review().expect("review").iter().all(|op| op.op_id != gone.op_id));
    assert_eq!(cache.keep_mine(&edit.op_id, Some(1)).expect("keep"), Kept::NoteGone);
    let kept = cache.save_as_new(&edit.op_id).expect("save as new").expect("saved");
    assert_eq!(kept.kind, OpKind::Create);
    assert_ne!(kept.note_id, "a");
}

/// Round 5 (1): a save from an editor opened before a purge keeps that generation in review, so keeping it never
/// edits or deletes the note that took its ID.
#[test]
fn a_pre_purge_save_kept_from_review_never_reaches_the_note_that_took_its_id() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 1, "before"), upsert("b", 1, "before")]);
    let (editor_a, editor_b) = (seen(&cache, "a"), seen(&cache, "b"));
    cache.observe_memory_generation(2).expect("purged");
    let generation = cache.generation().expect("generation");
    cache
        .apply_snapshot_then_changes(
            generation,
            &[note("a", 1, "another a"), note("b", 1, "another b")],
            &[],
            "g2",
        )
        .expect("snapshot");
    let edit = cache.edit_seen("a", &editor_a, draft("mine")).expect("save");
    let delete = cache.delete_seen("b", &editor_b).expect("confirm").expect("held");
    assert_eq!(edit.memory_generation, Some(1));
    assert_eq!(cache.keep_mine(&edit.op_id, Some(1)).expect("keep"), Kept::NoteGone);
    assert_eq!(cache.keep_mine(&delete.op_id, Some(1)).expect("keep"), Kept::Purged);
    assert!(
        cache.claim_next().expect("claim").is_empty(),
        "nothing reaches the new notes"
    );
}

/// Round 5 (2): an editor that showed a draft dropped since keeps its text for review, whether the draft edited a
/// note or created one.
#[test]
fn a_save_on_a_dropped_draft_goes_to_review() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 1, "one")]);
    let queued_edit = cache.edit("a", draft("draft")).expect("edit");
    let editor = seen(&cache, "a");
    cache.discard(&queued_edit.op_id).expect("discard");
    let late = cache.edit_seen("a", &editor, draft("mine")).expect("save");
    assert!(matches!(late.state, OpState::Conflict { deleted: false, .. }));

    let made = cache.create(draft("new")).expect("create");
    let editor = seen(&cache, &made.note_id);
    assert_eq!(cache.delete(&made.note_id).expect("cancel"), None);
    let late = cache
        .edit_seen(&made.note_id, &editor, draft("mine, new"))
        .expect("save");
    assert!(matches!(late.state, OpState::Conflict { deleted: true, .. }));
    assert_eq!(cache.pending().expect("pending"), 0);
    assert_eq!(cache.review().expect("review").len(), 2);
}

/// A Discard from a page drawn before memory went off, or access went, drops nothing; once read access is back it
/// works.
#[test]
fn a_draft_stays_while_the_person_cannot_read_the_project() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 1, "one")]);
    let queued = cache.edit("a", draft("mine")).expect("edit");
    let generation = cache.generation().expect("generation");
    cache.set_memory_off(generation).expect("off");
    let refused = cache.discard(&queued.op_id).expect_err("refused while off");
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
    cache.set_access(generation, Access::None).expect("no access");
    cache.discard(&queued.op_id).expect_err("refused without access");
    assert_eq!(cache.pending().expect("pending"), 1, "the draft stays");
    cache.set_access(generation, Access::Read).expect("read again");
    cache.discard(&queued.op_id).expect("discard");
    assert_eq!(cache.review().expect("review").len(), 0);
    assert_eq!(cache.pending().expect("pending"), 0);
}

/// Round 5 (3): dropping an unrelated draft in review leaves an edit that waits for another one waiting.
#[test]
fn dropping_another_draft_leaves_a_waiting_edit_waiting() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    feed(&mut cache, &[upsert("a", 1, "one")]);
    let gateway = seen(&cache, "a");
    let first = cache.edit("a", draft("A")).expect("A");
    cache.claim_next().expect("A goes out");
    let late = cache.edit_seen("a", &gateway, draft("B")).expect("B");
    let third = cache.edit("a", draft("C")).expect("C");
    cache.discard(&late.op_id).expect("drop B");
    cache.settle(generation, &first.op_id, saved(2)).expect("A saved");
    let next = cache.claim_next().expect("claim");
    assert_eq!(
        (next[0].op_id.as_str(), next[0].base_revision),
        (third.op_id.as_str(), Some(2))
    );
}

/// Round 5 (4): keeping a draft over a note that is here needs the revision review showed.
#[test]
fn keeping_a_draft_needs_the_revision_review_showed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    feed(&mut cache, &[upsert("a", 1, "one")]);
    let op = cache.edit("a", draft("mine")).expect("edit");
    cache.claim_next().expect("claim");
    let refused = Outcome::Refused("invalid_note".into());
    cache.settle(generation, &op.op_id, refused).expect("refused");
    let error = cache.keep_mine(&op.op_id, None).expect_err("no revision");
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(cache.pending().expect("pending"), 0, "it stays in review");
}

/// Round 6 (2): a delete queued elsewhere while an editor is open stands, and the editor's text waits for review.
#[test]
fn a_save_after_a_delete_was_queued_elsewhere_keeps_the_draft() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 1, "one")]);
    let editor = seen(&cache, "a");
    let deleted = cache.delete("a").expect("delete").expect("queued");
    let late = cache.edit_seen("a", &editor, draft("mine")).expect("save");
    assert!(matches!(late.state, OpState::Conflict { deleted: false, .. }));
    let review = cache.review().expect("review");
    assert_eq!(review[0].draft.as_ref().map(|draft| draft.body.as_str()), Some("mine"));
    let sent = cache.claim_next().expect("claim");
    assert_eq!((sent.len(), sent[0].op_id.as_str()), (1, deleted.op_id.as_str()));
    assert!(
        cache.note("a").expect("read").is_none(),
        "the delete still hides the note"
    );
}

/// Round 4 (6): no write is queued before the first sync named the project memory generation.
#[test]
fn a_write_before_the_first_sync_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    cache.set_access(generation, Access::Write).expect("access");
    let refused = cache.create(draft("early")).expect_err("not synced");
    assert_eq!(refused.to_string(), NOT_SYNCED);
    assert_eq!(cache.pending().expect("pending"), 0);
}

#[test]
fn a_relayed_write_delivered_twice_queues_once_even_after_it_left_the_outbox() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    feed(&mut cache, &[upsert("a", 1, "one")]);
    let op = stable_id(&["relay", "machine", "session", "edit", "a two"]);
    assert!(cache.edit_as("a", &op, draft("two")).expect("relay").is_some());
    assert!(cache.edit_as("a", &op, draft("two")).expect("again").is_none());
    // A local edit never joins the relayed one, so its ID stays the one Gateway sees.
    assert_ne!(cache.edit("a", draft("local")).expect("edit").op_id, op);
    let sent = cache.claim_next().expect("claim");
    assert_eq!(sent[0].op_id, op);
    cache.settle(generation, &op, saved(2)).expect("settle");
    drop(cache);
    let mut cache = open(&dir);
    assert!(cache.edit_as("a", &op, draft("two")).expect("after restart").is_none());
    assert!(cache.delete_as("a", &op).expect("same id, other kind").is_none());
    // One the person dropped stays answered too.
    let dropped = stable_id(&["relay", "machine", "session", "edit", "a three"]);
    cache.edit_as("a", &dropped, draft("three")).expect("relay");
    cache.discard(&dropped).expect("discard");
    assert!(cache.edit_as("a", &dropped, draft("three")).expect("again").is_none());
}

#[test]
fn a_refused_edit_sends_the_ones_after_it_to_review() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    feed(&mut cache, &[upsert("a", 1, "one")]);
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
    // The later edit was written on top of the refused one: it waits for the person too.
    assert!(cache.claim_next().expect("claim").is_empty());
    cache.discard(&first.op_id).expect("discard");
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
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    feed(&mut cache, &[upsert("a", 1, "one")]);
    // The editor opens on revision 1; the feed brings revision 2 while it is open.
    let seen = seen(&cache, "a");
    feed(&mut cache, &[upsert("a", 2, "theirs")]);
    let op = cache.edit_seen("a", &seen, draft("mine")).expect("save");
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
}

#[test]
fn a_replayed_answer_settles_without_making_up_a_note() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    let made = cache.create(draft("mine")).expect("create");
    let sent = cache.claim_next().expect("claim");
    cache.settle(generation, &sent[0].op_id, saved(1)).expect("settle");
    assert_eq!(cache.pending().expect("pending"), 0);
    assert!(
        cache.note(&made.note_id).expect("read").is_none(),
        "the feed brings Gateway's note"
    );
    feed(&mut cache, &[upsert(&made.note_id, 1, "mine")]);
    assert!(cache.note(&made.note_id).expect("read").is_some());
}
