use std::path::{Path, PathBuf};

use nexus_agent_memory::project::{Access, Draft, OpState, Outcome, ProjectCache, ProjectNote};

use super::project_notes::{ProjectNotes, ReviewRow, Settle, load, settle, settled, still_ready};

fn note(id: &str, revision: i64, body: &str) -> ProjectNote {
    ProjectNote {
        id: id.into(),
        revision,
        title: format!("Note {id}"),
        body: body.into(),
        tags: Vec::new(),
        created_at: String::new(),
        updated_at: String::new(),
        created_by: None,
        updated_by: None,
    }
}

fn draft(body: &str) -> Draft {
    Draft {
        title: "My edit".into(),
        body: body.into(),
        tags: Vec::new(),
        import_source: None,
    }
}

/// A cache synced to notes `a` and `b` at revision 1, with an edit of each that Gateway refused: `a` changed
/// elsewhere (now at revision 2), and `b` deleted elsewhere.
fn cache_with_review(dir: &Path) -> PathBuf {
    let path = ProjectCache::path(dir, "gateway|person|org", "prj_1");
    let mut cache = ProjectCache::open(&path).expect("open");
    let generation = cache.generation().expect("generation");
    cache.set_access(generation, Access::Write).expect("access");
    cache.observe_memory_generation(1).expect("memory generation");
    cache
        .apply_snapshot_then_changes(generation, &[note("a", 1, "a1"), note("b", 1, "b1")], &[], "c0")
        .expect("sync");
    cache.edit("a", draft("mine for a")).expect("edit a");
    cache.edit("b", draft("mine for b")).expect("edit b");
    for op in cache.claim_next().expect("claim") {
        let outcome = if op.note_id == "a" {
            Outcome::Conflict {
                revision: Some(2),
                deleted: false,
            }
        } else {
            Outcome::Conflict {
                revision: Some(2),
                deleted: true,
            }
        };
        cache.settle(generation, &op.op_id, outcome).expect("settle");
    }
    assert!(
        cache
            .review()
            .expect("review")
            .iter()
            .all(|op| op.state != OpState::Pending)
    );
    path
}

fn row<'a>(rows: &'a [ReviewRow], why: &str) -> &'a ReviewRow {
    rows.iter().find(|row| row.why == why).expect("a review row")
}

#[test]
fn an_edit_in_review_offers_what_can_still_happen_to_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = cache_with_review(dir.path());
    let project = load("Atlas".into(), path.clone()).expect("read").expect("a cache");
    assert_eq!(project.review.len(), 2);

    // Changed elsewhere: the note is still there, so the edit can be kept on top of what the page showed.
    let changed = row(&project.review, "Changed elsewhere since this edit.");
    assert_eq!((changed.keep, changed.save_as_new), (true, false));
    // Deleted elsewhere: nothing to keep it on; its text saves as a new note.
    let deleted = row(&project.review, "Deleted elsewhere since this edit.");
    assert_eq!((deleted.keep, deleted.save_as_new), (false, true));

    let kept = settle(&path, &changed.op_id, changed.shown, Settle::KeepMine).expect("keep");
    assert_eq!(kept, "Your edit is queued again.");
    let saved = settle(&path, &deleted.op_id, deleted.shown, Settle::SaveAsNew).expect("save as new");
    assert!(saved.starts_with("Saved as a new note"));

    let cache = ProjectCache::open(&path).expect("reopen");
    assert!(cache.review().expect("review").is_empty());
    assert_eq!(cache.pending().expect("pending"), 2);
}

#[test]
fn keeping_an_edit_on_a_version_the_page_never_showed_does_not_send_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = cache_with_review(dir.path());
    let project = load("Atlas".into(), path.clone()).expect("read").expect("a cache");
    let changed = row(&project.review, "Changed elsewhere since this edit.");
    // Another change arrives after the page read the note: Keep mine names the revision shown, so it doesn't
    // overwrite the newer one.
    let mut cache = ProjectCache::open(&path).expect("open");
    let generation = cache.generation().expect("generation");
    cache
        .apply_changes(
            generation,
            "c0",
            &[nexus_agent_memory::project::Change::Upsert {
                note: Box::new(note("a", 3, "a3")),
            }],
            "c1",
        )
        .expect("a newer change");
    drop(cache);
    let _ = settle(&path, &changed.op_id, changed.shown, Settle::KeepMine).expect("keep");
    let cache = ProjectCache::open(&path).expect("reopen");
    let sent = {
        let mut cache = cache;
        cache.claim_next().expect("claim")
    };
    assert!(
        sent.iter().all(|op| op.base_revision != Some(3)),
        "never sent on top of a version the person didn't see"
    );
}

#[test]
fn a_page_read_shows_each_edit_with_the_note_it_is_kept_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = cache_with_review(dir.path());
    let project = load("Atlas".into(), path).expect("read").expect("a cache");
    // The note's text and the revision Keep mine names come from the same read.
    let changed = row(&project.review, "Changed elsewhere since this edit.");
    assert_eq!(changed.draft.as_deref(), Some("mine for a"));
    assert_eq!((changed.current.as_deref(), changed.shown), (Some("a1"), Some(1)));
    // Deleted elsewhere: the person reads what Save as new would save, with no note beside it.
    let deleted = row(&project.review, "Deleted elsewhere since this edit.");
    assert_eq!(
        (deleted.draft.as_deref(), deleted.current.as_deref()),
        (Some("mine for b"), None)
    );
}

/// A cache synced to notes `a` and `b` at revision 1, with `access`.
fn synced(dir: &Path, access: Access) -> PathBuf {
    let path = ProjectCache::path(dir, "gateway|person|org", "prj_2");
    let mut cache = ProjectCache::open(&path).expect("open");
    let generation = cache.generation().expect("generation");
    cache.set_access(generation, access).expect("access");
    cache.observe_memory_generation(1).expect("memory generation");
    cache
        .apply_snapshot_then_changes(generation, &[note("a", 1, "a1"), note("b", 1, "b1")], &[], "c0")
        .expect("sync");
    path
}

fn shown(path: &Path, id: &str) -> Option<super::project_notes::NoteRow> {
    let project = load("Atlas".into(), path.to_path_buf())
        .expect("read")
        .expect("a cache");
    project.notes.into_iter().find(|note| note.note_id == id)
}

#[test]
fn a_deleted_note_hides_and_shows_again_with_the_reason_when_the_project_refuses_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = synced(dir.path(), Access::Write);
    let a = shown(&path, "a").expect("note a");
    assert!(a.delete);
    let said = super::project_notes::delete(&path, "a", &a.seen).expect("delete");
    assert_eq!(said, None, "a delete that works says nothing");
    assert_eq!(shown(&path, "a"), None, "hidden while the delete syncs");
    assert!(shown(&path, "b").is_some());
    // The note changed elsewhere before the delete arrived: Gateway answers 412.
    let mut cache = ProjectCache::open(&path).expect("open");
    let generation = cache.generation().expect("generation");
    for op in cache.claim_next().expect("claim") {
        let changed = Outcome::Conflict {
            revision: Some(2),
            deleted: false,
        };
        cache.settle(generation, &op.op_id, changed).expect("settle");
    }
    drop(cache);
    let back = shown(&path, "a").expect("shown again");
    assert_eq!((back.state, back.delete), (Some("Waits for you"), false));
    let project = load("Atlas".into(), path).expect("read").expect("a cache");
    assert_eq!(project.review[0].why, "Changed elsewhere since you deleted it.");
}

#[test]
fn a_reader_gets_no_delete_and_a_note_never_sent_is_simply_dropped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let read_only = synced(dir.path(), Access::Read);
    assert!(
        !shown(&read_only, "a").expect("note a").delete,
        "read-only members can't delete"
    );
    // A note made here and not sent yet: its delete cancels it, and nothing goes to Gateway.
    let other = tempfile::tempdir().expect("temp dir");
    let path = synced(other.path(), Access::Write);
    let mut cache = ProjectCache::open(&path).expect("open");
    let made = cache.create(draft("new here")).expect("create");
    drop(cache);
    let fresh = shown(&path, &made.note_id).expect("the new note");
    assert_eq!(fresh.state, Some("Not sent yet"));
    super::project_notes::delete(&path, &made.note_id, &fresh.seen).expect("delete");
    assert_eq!(shown(&path, &made.note_id), None);
    assert_eq!(ProjectCache::open(&path).expect("open").pending().expect("pending"), 0);
}

#[test]
fn a_confirm_deletes_the_version_it_showed_not_a_newer_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = synced(dir.path(), Access::Write);
    let confirmed = shown(&path, "a").expect("note a").seen;
    // A newer version syncs while the confirm is open.
    let mut cache = ProjectCache::open(&path).expect("open");
    let generation = cache.generation().expect("generation");
    cache
        .apply_changes(
            generation,
            "c0",
            &[nexus_agent_memory::project::Change::Upsert {
                note: Box::new(note("a", 2, "a2")),
            }],
            "c1",
        )
        .expect("a newer change");
    drop(cache);
    assert_ne!(
        shown(&path, "a").expect("note a").seen,
        confirmed,
        "the confirm hides on a new version"
    );
    super::project_notes::delete(&path, "a", &confirmed).expect("delete");
    let sent = ProjectCache::open(&path).expect("open").claim_next().expect("claim");
    assert!(
        sent.iter().all(|op| op.base_revision != Some(2)),
        "never deletes a version the person didn't confirm"
    );
}

/// A confirm drawn for note `a` and clicked after `b`'s Delete took over deletes nothing: neither `a` nor `b`.
#[test]
fn a_confirm_drawn_for_another_note_deletes_nothing() {
    use super::project_notes::{Target, take_confirmed};
    let dir = tempfile::tempdir().expect("temp dir");
    let path = synced(dir.path(), Access::Write);
    let target = |id: &str| -> Target { (path.clone(), id.into(), shown(&path, id).expect("shown").seen) };
    let (a, b) = (target("a"), target("b"));
    let mut confirming = Some(b.clone());
    assert_eq!(take_confirmed(&mut confirming, &a), None, "a's stale click");
    assert_eq!(confirming.as_ref(), Some(&b), "b's confirm stays open");
    assert_eq!(take_confirmed(&mut confirming, &b), Some(b));
    assert_eq!(confirming, None);
}

/// The confirm follows its note through a refresh and a reorder, and goes with the note, its version or its Delete.
#[test]
fn a_confirm_lasts_only_while_its_row_still_shows_that_note_with_delete() {
    use super::project_notes::{Target, confirm_still_shown};
    let dir = tempfile::tempdir().expect("temp dir");
    let path = synced(dir.path(), Access::Write);
    let other = tempfile::tempdir().expect("temp dir");
    let other_path = synced(other.path(), Access::Write);
    let page = |path: &Path| {
        load("Atlas".into(), path.to_path_buf())
            .expect("read")
            .expect("a cache")
    };
    let a: Target = (path.clone(), "a".into(), shown(&path, "a").expect("note a").seen);
    let keeps = |projects: &[ProjectNotes]| confirm_still_shown(Some(a.clone()), projects);

    // A refresh, notes reordered, another project first: the same note at the same version keeps its confirm.
    let mut reordered = page(&path);
    reordered.notes.reverse();
    assert_eq!(keeps(&[page(&other_path), reordered]), Some(a.clone()));
    // Note `a` of another project is not this note.
    assert_eq!(keeps(&[page(&other_path)]), None);
    // The project leaves the page.
    assert_eq!(keeps(&[]), None);
    // The person can only read now: the row loses Delete.
    let mut cache = ProjectCache::open(&path).expect("open");
    let generation = cache.generation().expect("generation");
    cache.set_access(generation, Access::Read).expect("read only");
    assert_eq!(keeps(&[page(&path)]), None);
    // A newer version syncs: the confirm showed another one.
    cache.set_access(generation, Access::Write).expect("write again");
    cache
        .apply_changes(
            generation,
            "c0",
            &[nexus_agent_memory::project::Change::Upsert {
                note: Box::new(note("a", 2, "a2")),
            }],
            "c1",
        )
        .expect("a newer change");
    assert_eq!(keeps(&[page(&path)]), None);
}

/// The only delete queued in `path`, as (note ID, base revision).
fn queued_delete(path: &Path) -> Vec<(String, Option<i64>)> {
    let sent = ProjectCache::open(path).expect("open").claim_next().expect("claim");
    sent.into_iter()
        .filter(|op| op.kind == nexus_agent_memory::project::OpKind::Delete)
        .map(|op| (op.note_id, op.base_revision))
        .collect()
}

/// A confirm pressed while another Memory action runs deletes nothing yet, and stays; pressed again once the page is
/// free, it queues the delete of the version it showed.
#[gpui_kit::test]
fn a_confirm_pressed_while_the_page_is_busy_stays_open(cx: &mut super::TestAppContext) {
    let temp = tempfile::tempdir().expect("temp dir");
    let path = synced(temp.path(), Access::Write);
    let target: super::project_notes::Target = (path.clone(), "a".into(), shown(&path, "a").expect("note a").seen);
    let store = super::Store::new(temp.path().join("memory"));
    let page = cx.update(|cx| super::build_view(Ok(store), None, cx));
    cx.run_until_parked();
    page.update(cx, |page, cx| {
        page.busy = true;
        page.confirming_note = Some(target.clone());
        page.delete_note(&target, cx);
        assert_eq!(page.confirming_note.as_ref(), Some(&target), "the confirm waits");
    });
    assert!(shown(&path, "a").is_some(), "nothing deleted while busy");
    page.update(cx, |page, cx| {
        page.busy = false;
        page.delete_note(&target, cx);
    });
    cx.run_until_parked();
    assert_eq!(queued_delete(&path), [("a".to_string(), Some(1))]);
}

/// On the page: a refresh where the note lost Delete drops its confirm, which doesn't come back with Delete. A confirm
/// opened again lasts through a refresh that reorders the notes and puts another project first, and pressing it
/// queues the delete of that note at the version it showed.
#[gpui_kit::test]
fn the_page_drops_a_stale_confirm_and_deletes_the_shown_version_after_a_reorder(cx: &mut super::TestAppContext) {
    use super::project_notes::Target;
    let temp = tempfile::tempdir().expect("temp dir");
    let path = synced(temp.path(), Access::Write);
    let other_dir = tempfile::tempdir().expect("temp dir");
    let other = synced(other_dir.path(), Access::Write);
    let read = |path: &Path| {
        load("Atlas".into(), path.to_path_buf())
            .expect("read")
            .expect("a cache")
    };
    let a: Target = (path.clone(), "a".into(), shown(&path, "a").expect("note a").seen);
    let store = super::Store::new(temp.path().join("memory"));
    let page = cx.update(|cx| super::build_view(Ok(store), None, cx));
    cx.run_until_parked();
    let access = |value| {
        let mut cache = ProjectCache::open(&path).expect("open");
        let generation = cache.generation().expect("generation");
        cache.set_access(generation, value).expect("access");
    };

    page.update(cx, |page, _| page.confirming_note = Some(a.clone()));
    access(Access::Read);
    page.update(cx, |page, _| {
        page.show_project_memory(vec![read(&path)]);
        assert_eq!(page.confirming_note, None, "no Delete, no confirm");
    });
    access(Access::Write);
    page.update(cx, |page, _| {
        page.show_project_memory(vec![read(&path)]);
        assert_eq!(page.confirming_note, None, "it doesn't come back with Delete");
    });

    page.update(cx, |page, cx| {
        page.confirming_note = Some(a.clone());
        let mut reordered = read(&path);
        reordered.notes.reverse();
        page.show_project_memory(vec![read(&other), reordered]);
        assert_eq!(page.confirming_note.as_ref(), Some(&a), "a reorder keeps it");
        page.delete_note(&a, cx);
    });
    cx.run_until_parked();
    assert_eq!(queued_delete(&path), [("a".to_string(), Some(1))]);
    assert!(queued_delete(&other).is_empty(), "the other project's `a` stays");
}

#[test]
fn a_delete_waits_while_an_edit_of_the_note_is_in_review() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = cache_with_review(dir.path());
    let a = shown(&path, "a").expect("note a");
    let refused = super::project_notes::delete(&path, "a", &a.seen).expect_err("refused");
    assert_eq!(refused.to_string(), nexus_agent_memory::project::IN_REVIEW);
    assert!(shown(&path, "a").is_some(), "the note stays");
    let cache = ProjectCache::open(&path).expect("reopen");
    assert_eq!(cache.review().expect("review").len(), 2, "the edit still waits");
}

#[test]
fn without_write_access_only_discard_is_offered_and_without_read_access_nothing_shows() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = cache_with_review(dir.path());
    let mut cache = ProjectCache::open(&path).expect("open");
    let generation = cache.generation().expect("generation");
    cache.set_access(generation, Access::Read).expect("read only");
    let project = load("Atlas".into(), path.clone()).expect("read").expect("a cache");
    assert_eq!(project.review.len(), 2);
    assert!(project.review.iter().all(|row| !row.keep && !row.save_as_new));

    cache.set_access(generation, Access::None).expect("no access");
    assert_eq!(load("Atlas".into(), path).expect("read"), None);
    // The drafts stay in the outbox for when access comes back.
    assert_eq!(cache.review().expect("review").len(), 2);
}

#[test]
fn a_read_that_started_before_access_went_does_not_bring_the_notes_back() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = cache_with_review(dir.path());
    let atlas = load("Atlas".into(), path.clone()).expect("read").expect("a cache");
    let ready = vec![("Atlas".to_string(), path)];
    // A page action read the notes at change 4; a change came (5), and the page shows nothing yet.
    assert!(settled(vec![atlas.clone()], 4, Vec::new(), 5, &ready).is_empty());
    // A read with no change since it started is shown.
    assert_eq!(
        settled(vec![atlas.clone()], 5, Vec::new(), 5, &ready),
        vec![atlas.clone()]
    );
    // Even a fresh read drops a project whose access went meanwhile.
    assert!(settled(vec![atlas], 5, Vec::new(), 5, &[]).is_empty());
}

#[test]
fn a_revoked_project_leaves_the_page_while_another_keeps_syncing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let atlas_cache = cache_with_review(&dir.path().join("a"));
    let atlas = load("Atlas".into(), atlas_cache).expect("read").expect("a cache");
    let beta = ProjectNotes {
        name: "Beta".into(),
        ..atlas.clone()
    };
    let beta = ProjectNotes {
        cache: dir.path().join("beta.db"),
        ..beta
    };
    // Atlas lost read access; Beta keeps syncing and moving the counter, so every full read is discarded as stale.
    let ready = vec![("Beta".to_string(), beta.cache.clone())];
    let mut shown = vec![atlas.clone(), beta.clone()];
    for change in 1..5 {
        shown = settled(vec![atlas.clone(), beta.clone()], change, shown, change + 1, &ready);
        assert_eq!(shown, vec![beta.clone()], "Atlas is gone at once, Beta stays");
    }
    assert_eq!(still_ready(vec![atlas, beta.clone()], &ready), vec![beta]);
}
