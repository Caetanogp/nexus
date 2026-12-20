use super::*;

pub(super) fn note(id: &str, revision: i64, body: &str) -> ProjectNote {
    ProjectNote {
        id: id.into(),
        revision,
        title: format!("Note {id}"),
        body: body.into(),
        tags: Vec::new(),
        created_at: String::new(),
        updated_at: format!("2026-12-19T12:00:{revision:02}.000Z"),
        created_by: None,
        updated_by: None,
    }
}

pub(super) fn upsert(id: &str, revision: i64, body: &str) -> Change {
    Change::Upsert {
        note: Box::new(note(id, revision, body)),
    }
}

pub(super) fn delete(id: &str, revision: i64) -> Change {
    Change::Delete {
        tombstone: Tombstone {
            id: id.into(),
            revision,
        },
    }
}

pub(super) fn draft(body: &str) -> Draft {
    Draft {
        title: title_for(None, None, body),
        body: body.into(),
        ..Draft::default()
    }
}

pub(super) fn bodies(cache: &ProjectCache) -> Vec<(String, String, SyncState)> {
    let mut shown: Vec<_> = cache
        .notes()
        .expect("read notes")
        .into_iter()
        .map(|view| (view.note.id, view.note.body, view.state))
        .collect();
    shown.sort();
    shown
}

pub(super) fn open(dir: &tempfile::TempDir) -> ProjectCache {
    ProjectCache::open(&ProjectCache::path(dir.path(), "gateway|person|org", "prj_1")).expect("open the cache")
}

#[test]
fn applying_the_same_changes_twice_is_safe() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    let page = [upsert("a", 1, "one"), upsert("b", 2, "two"), delete("b", 3)];
    assert_eq!(cache.apply_changes(generation, &page, "c1").expect("apply"), 3);
    assert_eq!(cache.apply_changes(generation, &page, "c1").expect("apply again"), 0);
    // A late upsert of a deleted note, or an older revision, changes nothing: deletion is final per ID.
    let late = [upsert("b", 2, "two again"), upsert("a", 1, "stale")];
    assert_eq!(cache.apply_changes(generation, &late, "c2").expect("apply late"), 0);
    assert_eq!(bodies(&cache), [("a".into(), "one".into(), SyncState::Synced)]);
    assert_eq!(cache.cursor().expect("cursor").as_deref(), Some("c2"));
}

#[test]
fn a_paged_snapshot_replaces_the_cache_only_on_its_last_page() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    cache
        .apply_changes(generation, &[upsert("stale", 1, "old")], "c0")
        .expect("seed");
    cache.reset().expect("reset");
    let generation = cache.generation().expect("generation");
    let first = cache
        .apply_snapshot_page(generation, &[note("a", 1, "one")], "h1", true, false)
        .expect("first page");
    assert!(!first);
    // Until the last page, the old cache still shows and no cursor is stored.
    assert_eq!(bodies(&cache), [("stale".into(), "old".into(), SyncState::Synced)]);
    assert_eq!(cache.cursor().expect("cursor"), None);
    let wrong = cache.apply_snapshot_page(generation, &[note("b", 1, "two")], "other", false, true);
    assert!(wrong.is_err(), "pages from another view are refused");
    cache
        .apply_snapshot_page(generation, &[note("b", 1, "two")], "h1", false, true)
        .expect("last page");
    assert_eq!(
        bodies(&cache),
        [
            ("a".into(), "one".into(), SyncState::Synced),
            ("b".into(), "two".into(), SyncState::Synced)
        ]
    );
    assert_eq!(cache.cursor().expect("cursor").as_deref(), Some("h1"));
}

#[test]
fn a_reset_refreshes_from_snapshot_drops_stale_notes_and_reconciles_the_outbox() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir).with_clock(|| 1_000);
    let generation = cache.generation().expect("generation");
    cache
        .apply_changes(
            generation,
            &[
                upsert("kept", 1, "k"),
                upsert("edited", 1, "e"),
                upsert("removed", 1, "r"),
            ],
            "c1",
        )
        .expect("seed");
    let young = cache.create(draft("young create")).expect("create");
    let committed = cache.create(draft("committed create")).expect("create");
    cache.edit("edited", draft("my edit")).expect("edit");
    cache.edit("removed", draft("edit of a removed note")).expect("edit");
    cache.delete("kept").expect("delete");
    // An old create, made long before: the clock moves past the send window.
    let old = cache.create(draft("old create")).expect("create");
    drop(cache);
    let mut cache = open(&dir).with_clock(|| 1_000 + outbox::SEND_WINDOW_SECS + 1);
    cache
        .db
        .execute(
            "update outbox set created_at = 1000 + ?2 where op_id != ?1",
            rusqlite::params![old.op_id, outbox::SEND_WINDOW_SECS as i64],
        )
        .expect("make every operation but one young");

    // Gateway answers 410 memory_reset_required: the cache refreshes from a fresh snapshot.
    cache.reset().expect("reset");
    let generation = cache.generation().expect("generation");
    let snapshot = [
        note("kept", 1, "k"),
        note("edited", 2, "theirs"),
        note(&committed.note_id, 1, "committed create"),
    ];
    assert!(
        cache
            .apply_snapshot_page(generation, &snapshot, "h2", true, true)
            .expect("snapshot")
    );
    // The snapshot's view leaves out later changes: nothing is sent until they are read, across a restart too.
    drop(cache);
    let mut cache = open(&dir).with_clock(|| 1_000 + outbox::SEND_WINDOW_SECS + 1);
    assert!(cache.claim_next().expect("claim").is_empty());
    let reconciled = cache
        .finish_catch_up(generation)
        .expect("catch up")
        .expect("a snapshot waited for it");

    // The committed create left the outbox, the young one waits to be sent, the old one and the edit of a note that
    // is gone wait for the person. The edit of a changed note is sent, and Gateway's If-Match check decides.
    assert_eq!(
        reconciled,
        Reconciled {
            done: 1,
            to_review: 2,
            to_send: 3
        }
    );
    let review: Vec<_> = cache
        .review()
        .expect("review")
        .into_iter()
        .map(|op| (op.note_id, op.state))
        .collect();
    assert!(review.contains(&(old.note_id.clone(), OpState::Expired)));
    assert!(review.contains(&(
        "removed".into(),
        OpState::Conflict {
            revision: None,
            deleted: true
        }
    )));
    let shown = bodies(&cache);
    assert!(
        !shown.iter().any(|(id, ..)| id == "removed"),
        "the stale note left the cache"
    );
    assert!(
        !shown.iter().any(|(id, ..)| id == "kept"),
        "a queued delete still hides its note"
    );
    assert!(shown.contains(&(young.note_id.clone(), "young create".into(), SyncState::Pending)));
    assert!(shown.contains(&("edited".into(), "my edit".into(), SyncState::Pending)));
    // Expired: never sent again without a fresh action.
    let sent: Vec<_> = cache
        .claim_next()
        .expect("claim")
        .into_iter()
        .map(|op| op.note_id)
        .collect();
    assert!(!sent.contains(&old.note_id));
    assert!(
        !sent.contains(&"removed".to_string()),
        "an edit never upserts a missing note"
    );
}

#[test]
fn a_sync_pass_from_before_a_reset_or_purge_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let before = cache.generation().expect("generation");
    cache.purge_notes().expect("purge");
    let late = cache.apply_changes(before, &[upsert("a", 1, "late")], "c1");
    assert!(late.is_err_and(|error| cache::is_stale(&error)));
    let late = cache.apply_snapshot_then_changes(before, &[note("a", 1, "late")], &[], "c1");
    assert!(late.is_err_and(|error| cache::is_stale(&error)));
    assert!(bodies(&cache).is_empty());
    assert_eq!(cache.cursor().expect("cursor"), None);
}

#[test]
fn access_revoked_clears_the_cache_and_holds_the_outbox() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    cache
        .apply_changes(generation, &[upsert("a", 1, "secret")], "c1")
        .expect("seed");
    cache.set_access(Access::Write).expect("access");
    let mine = cache.create(draft("my draft")).expect("create");
    // A session's tools opened the cache before access was lost, and keep their handle.
    let tools = ProjectCache::open_existing(&ProjectCache::path(dir.path(), "gateway|person|org", "prj_1"))
        .expect("open")
        .expect("exists");
    assert_eq!(tools.access().expect("access"), Access::Write);
    // Gateway answers 403 memory_read_forbidden.
    cache.purge_notes().expect("purge");
    assert_eq!(cache.cursor().expect("cursor"), None);
    assert_eq!(bodies(&cache), [(mine.note_id, "my draft".into(), SyncState::Pending)]);
    // The running tools see access is gone at their next call, so they show nothing, held drafts included.
    assert_eq!(tools.access().expect("access"), Access::None);
    assert!(
        !tools
            .notes()
            .expect("notes")
            .iter()
            .any(|view| view.note.body == "secret")
    );
}

#[test]
fn signing_out_removes_every_project_cache_of_the_account() {
    let dir = tempfile::tempdir().expect("temp dir");
    let other = ProjectCache::path(dir.path(), "gateway|someone-else|org", "prj_1");
    drop(ProjectCache::open(&other).expect("open another account's cache"));
    let mut cache = open(&dir);
    cache.create(draft("note")).expect("create");
    drop(cache);
    ProjectCache::remove_account(dir.path(), "gateway|person|org").expect("remove");
    let path = ProjectCache::path(dir.path(), "gateway|person|org", "prj_1");
    assert!(!path.exists());
    assert!(ProjectCache::open_existing(&path).expect("open").is_none());
    assert!(other.exists(), "another account's cache stays");
}

#[test]
fn a_title_comes_from_the_name_then_the_description_then_the_text() {
    assert_eq!(title_for(Some(" Release "), Some("d"), "t"), "Release");
    assert_eq!(title_for(Some(""), Some("\n Steps\nmore"), "t"), "Steps");
    assert_eq!(title_for(None, None, "\n\nFirst line\nsecond"), "First line");
    assert_eq!(title_for(None, None, &"é".repeat(300)).chars().count(), TITLE_CHARS);
}

#[test]
fn a_stable_id_is_the_same_for_the_same_parts_only() {
    assert_eq!(stable_id(&["import", "n1"]), stable_id(&["import", "n1"]));
    assert_ne!(stable_id(&["import", "n1"]), stable_id(&["import", "n2"]));
    assert_ne!(stable_id(&["a", "bc"]), stable_id(&["ab", "c"]));
}

#[test]
fn a_note_edited_during_snapshot_paging_returns_with_the_catch_up() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = open(&dir);
    let generation = cache.generation().expect("generation");
    // Page 1 at head H; "b" is edited after H, so page 2 leaves it out (D61). Absence makes no tombstone.
    assert!(
        !cache
            .apply_snapshot_page(generation, &[note("a", 1, "one")], "h", true, false)
            .expect("page 1")
    );
    assert!(
        cache
            .apply_snapshot_page(generation, &[], "h", false, true)
            .expect("page 2")
    );
    assert!(!bodies(&cache).iter().any(|(id, ..)| id == "b"));
    cache
        .apply_changes(generation, &[upsert("b", 2, "edited")], "h2")
        .expect("catch up");
    cache.finish_catch_up(generation).expect("finish");
    assert_eq!(
        bodies(&cache),
        [
            ("a".into(), "one".into(), SyncState::Synced),
            ("b".into(), "edited".into(), SyncState::Synced)
        ]
    );
}
