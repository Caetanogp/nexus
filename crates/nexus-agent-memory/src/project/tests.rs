use super::*;

pub(super) const ACCOUNT: &str = "gateway|person|org";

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

pub(super) fn path(dir: &tempfile::TempDir) -> std::path::PathBuf {
    ProjectCache::path(dir.path(), ACCOUNT, "prj_1")
}

/// Open the cache as it is on disk.
pub(super) fn open(dir: &tempfile::TempDir) -> ProjectCache {
    ProjectCache::open(&path(dir)).expect("open the cache")
}

/// A first open and sync: write access, memory generation 1, an empty project at cursor `c0`.
pub(super) fn synced(dir: &tempfile::TempDir) -> ProjectCache {
    let mut cache = open(dir);
    let generation = cache.generation().expect("generation");
    cache.set_access(generation, Access::Write).expect("access");
    cache.observe_memory_generation(1).expect("generation 1");
    cache
        .apply_snapshot_then_changes(generation, &[], &[], "c0")
        .expect("first sync");
    cache
}

/// Apply a page of changes after the stored cursor, as the next read would.
pub(super) fn feed(cache: &mut ProjectCache, changes: &[Change]) -> usize {
    let generation = cache.generation().expect("generation");
    let from = cache.cursor().expect("cursor").expect("a live cursor");
    cache
        .apply_changes(generation, &from, changes, &format!("{from}+"))
        .expect("apply changes")
}

#[test]
fn applying_the_same_changes_twice_is_safe() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let generation = cache.generation().expect("generation");
    let page = [upsert("a", 1, "one"), upsert("b", 2, "two"), delete("b", 3)];
    assert_eq!(cache.apply_changes(generation, "c0", &page, "c1").expect("apply"), 3);
    // The same page delivered again after its cursor was stored is late: it writes nothing.
    let again = cache.apply_changes(generation, "c0", &page, "c1");
    assert!(again.is_err_and(|error| is_stale(&error)));
    // Read again from the stored cursor, the same changes change nothing: deletion is final per ID.
    let late = [upsert("b", 2, "two again"), upsert("a", 1, "stale")];
    assert_eq!(
        cache.apply_changes(generation, "c1", &late, "c2").expect("apply late"),
        0
    );
    assert_eq!(bodies(&cache), [("a".into(), "one".into(), SyncState::Synced)]);
    assert_eq!(cache.cursor().expect("cursor").as_deref(), Some("c2"));
}

#[test]
fn a_snapshot_replaces_the_cache_only_once_its_changes_are_caught_up() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("stale", 1, "old")]);
    cache.reset().expect("reset");
    let generation = cache.generation().expect("generation");
    assert_eq!(cache.next_read().expect("next"), NextRead::Snapshot);
    cache
        .apply_snapshot_page(generation, &[note("a", 1, "one")], "h1", true, false)
        .expect("first page");
    let wrong = cache.apply_snapshot_page(generation, &[note("b", 1, "two")], "other", false, true);
    assert!(wrong.is_err(), "pages from another view are refused");
    cache
        .apply_snapshot_page(generation, &[note("b", 1, "two")], "h1", false, true)
        .expect("last page");
    // Staged, not swapped in: the old cache still shows, and no cursor is stored.
    assert_eq!(bodies(&cache), [("stale".into(), "old".into(), SyncState::Synced)]);
    assert_eq!(cache.cursor().expect("cursor"), None);
    assert_eq!(cache.next_read().expect("next"), NextRead::CatchUp("h1".into()));
    cache
        .apply_changes(generation, "h1", &[delete("a", 2)], "h2")
        .expect("catch up");
    cache
        .finish_catch_up(generation)
        .expect("swap")
        .expect("a snapshot waited");
    assert_eq!(bodies(&cache), [("b".into(), "two".into(), SyncState::Synced)]);
    assert_eq!(cache.next_read().expect("next"), NextRead::Changes("h2".into()));
}

#[test]
fn a_reset_refreshes_from_snapshot_drops_stale_notes_and_reconciles_the_outbox() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir).with_clock(|| 1_000);
    feed(
        &mut cache,
        &[
            upsert("kept", 1, "k"),
            upsert("edited", 1, "e"),
            upsert("removed", 1, "r"),
        ],
    );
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

    // Gateway answers 410 memory_reset_required (expired): the cache refreshes from a fresh snapshot.
    cache.reset().expect("reset");
    let generation = cache.generation().expect("generation");
    let snapshot = [
        note("kept", 1, "k"),
        note("edited", 2, "theirs"),
        note(&committed.note_id, 1, "committed create"),
    ];
    cache
        .apply_snapshot_page(generation, &snapshot, "h2", true, true)
        .expect("snapshot");
    // Nothing is sent until the changes after the snapshot are read, across a restart too.
    drop(cache);
    let mut cache = open(&dir).with_clock(|| 1_000 + outbox::SEND_WINDOW_SECS + 1);
    assert!(cache.claim_next().expect("claim").is_empty());
    cache.apply_changes(generation, "h2", &[], "h3").expect("catch up");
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
    let sent: Vec<_> = cache
        .claim_next()
        .expect("claim")
        .into_iter()
        .map(|op| op.note_id)
        .collect();
    assert!(
        !sent.contains(&old.note_id),
        "expired: never sent without a fresh action"
    );
    assert!(
        !sent.contains(&"removed".to_string()),
        "an edit never upserts a missing note"
    );
}

/// D77: after a purge, the purged text leaves this computer at once, even when the snapshot that would replace it
/// never comes.
#[test]
fn a_purge_reset_drops_note_text_at_once_even_if_the_snapshot_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 1, "purged secret")]);
    cache.edit("a", draft("my draft")).expect("edit");

    // Gateway answers 410 memory_reset_required, reason purged. The snapshot read after it fails.
    assert_eq!(cache.reset_after_purge().expect("purged"), 1);
    drop(cache);
    let mut cache = open(&dir);
    let text: i64 = cache
        .db
        .query_row(
            "select count(*) from notes where note like '%purged secret%'",
            [],
            |row| row.get(0),
        )
        .expect("count");
    assert_eq!(text, 0);
    assert!(bodies(&cache).is_empty());
    assert_eq!(cache.next_read().expect("next"), NextRead::Snapshot);
    // The draft is held for the person, never sent across the purge.
    assert!(cache.claim_next().expect("claim").is_empty());
    assert_eq!(
        cache.review().expect("review")[0].state,
        OpState::Refused(GENERATION_CHANGED.into())
    );
}

/// A purge starts IDs and revisions over: a note at an ID and revision held before it is a new note, not a late
/// copy of the old one.
#[test]
fn a_new_memory_generation_starts_the_notes_over() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 1, "before"), delete("a", 2)]);
    let before = cache.generation().expect("generation");
    cache.observe_memory_generation(2).expect("generation 2");
    assert!(
        cache
            .apply_changes(before, "c0+", &[], "late")
            .is_err_and(|error| is_stale(&error)),
        "a sync pass from before writes nothing"
    );
    assert_eq!(cache.next_read().expect("next"), NextRead::Snapshot);
    let generation = cache.generation().expect("generation");
    cache
        .apply_snapshot_then_changes(generation, &[note("a", 1, "after")], &[], "g2")
        .expect("snapshot");
    assert_eq!(bodies(&cache), [("a".into(), "after".into(), SyncState::Synced)]);
}

#[test]
fn a_sync_pass_from_before_a_reset_or_purge_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    let before = cache.generation().expect("generation");
    cache.purge_notes().expect("purge");
    let late = cache.apply_changes(before, "c0", &[upsert("a", 1, "late")], "c1");
    assert!(late.is_err_and(|error| is_stale(&error)));
    let late = cache.apply_snapshot_then_changes(before, &[note("a", 1, "late")], &[], "c1");
    assert!(late.is_err_and(|error| is_stale(&error)));
    let late = cache.set_access(before, Access::Write);
    assert!(late.is_err_and(|error| is_stale(&error)), "late access can't come back");
    assert_eq!(cache.access().expect("access"), Access::None);
    assert_eq!(cache.cursor().expect("cursor"), None);
}

#[test]
fn access_revoked_clears_the_cache_and_holds_the_outbox() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 1, "secret")]);
    cache.create(draft("my draft")).expect("create");
    // A session's tools opened the cache before access was lost, and keep their handle.
    let mut tools = ProjectCache::open_existing(&path(&dir)).expect("open").expect("exists");
    assert_eq!(bodies(&tools).len(), 2);
    let instance = cache.instance().expect("instance");
    // Gateway answers 403 memory_read_forbidden.
    cache.purge_notes().expect("purge");
    // The same cache, with its held drafts: a session bound to it still is, and reopening it makes no new one.
    assert_eq!(cache.instance().expect("instance"), instance);
    assert_eq!(open(&dir).instance().expect("instance"), instance);
    assert_eq!(cache.cursor().expect("cursor"), None);
    assert_eq!(cache.pending().expect("pending"), 1, "the outbox is held");
    // The running tools follow at their next call: they show nothing, held drafts included, and queue nothing.
    assert!(bodies(&tools).is_empty());
    let refused = tools.create(draft("another")).expect_err("no access");
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
}

/// When access comes back read-only, waiting edits go to review rather than wait for a write Gateway refuses.
#[test]
fn read_only_access_sends_waiting_edits_to_review() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 1, "one")]);
    cache.edit("a", draft("mine")).expect("edit");
    let generation = cache.generation().expect("generation");
    cache.set_access(generation, Access::Read).expect("read only");
    assert!(cache.claim_next().expect("claim").is_empty());
    assert_eq!(
        cache.review().expect("review")[0].state,
        OpState::Refused(WRITE_FORBIDDEN.into())
    );
    assert_eq!(bodies(&cache), [("a".into(), "one".into(), SyncState::Review)]);
    let refused = cache.edit("a", draft("again")).expect_err("read only");
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
}

/// The outbox of the first development layout (a7e6e6bd), verbatim.
const EARLIER_LAYOUT: &str = "
create table if not exists meta (key text primary key, value text not null);
create table if not exists notes (id text primary key, revision integer not null, note text not null);
create table if not exists tombstones (id text primary key, revision integer not null);
create table if not exists snapshot_stage (id text primary key, revision integer not null, note text not null);
create table if not exists outbox (
    op_id text primary key,
    seq integer not null,
    note_id text not null,
    kind text not null,
    base_revision integer,
    draft text,
    state text not null default 'pending',
    conflict_revision integer,
    conflict_deleted integer not null default 0,
    refused text,
    created_at integer not null,
    attempts integer not null default 0,
    memory_generation integer
);
create index if not exists outbox_note on outbox (note_id, seq);
create table if not exists settled (op_id text primary key, at integer not null);
create table if not exists generation (id integer primary key check (id = 1), value integer not null);
insert or ignore into generation (id, value) values (1, 0);
";

/// D89: a cache a development build left in an earlier layout is replaced; one with queued edits is kept aside.
#[test]
fn a_cache_of_an_earlier_layout_is_replaced_and_queued_edits_are_kept_aside() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = path(&dir);
    std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
    let earlier = |queued: bool| {
        let db = rusqlite::Connection::open(&file).expect("raw");
        db.execute_batch(EARLIER_LAYOUT).expect("earlier layout");
        db.execute("insert into notes (id, revision, note) values ('a', 1, '{}')", [])
            .expect("a note");
        if queued {
            db.execute(
                "insert into outbox (op_id, seq, note_id, kind, draft, created_at, attempts) \
                 values ('op', 1, 'a', 'edit', '{\"title\":\"t\",\"body\":\"mine\"}', 1, 1)",
                [],
            )
            .expect("a queued edit");
        }
    };
    let aside = || {
        std::fs::read_dir(file.parent().expect("folder"))
            .expect("list")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".pre-v1-"))
            .count()
    };

    // Nothing queued: the file is replaced, and a session's tools never see the old one.
    earlier(false);
    assert!(ProjectCache::open_existing(&file).expect("open").is_none());
    let cache = open(&dir);
    assert!(bodies(&cache).is_empty());
    assert_eq!(cache.cursor().expect("cursor"), None, "the next read is a snapshot");
    assert_eq!(aside(), 0);
    drop(cache);
    ProjectCache::remove(&file).expect("remove");

    // A queued edit that is still only in the WAL of a connection that never closed: the copy kept aside has it.
    let writer = rusqlite::Connection::open(&file).expect("raw");
    writer.pragma_update(None, "journal_mode", "wal").expect("wal");
    writer
        .pragma_update(None, "wal_autocheckpoint", 0)
        .expect("no checkpoint");
    drop(writer.query_row("select 1", [], |_| Ok(())));
    {
        let db = rusqlite::Connection::open(&file).expect("raw");
        db.execute_batch(EARLIER_LAYOUT).expect("earlier layout");
    }
    writer
        .execute(
            "insert into outbox (op_id, seq, note_id, kind, draft, created_at, attempts) \
             values ('op', 1, 'a', 'edit', '{\"title\":\"t\",\"body\":\"mine\"}', 1, 1)",
            [],
        )
        .expect("a queued edit, in the WAL");
    let mut cache = open(&dir);
    assert_eq!(cache.pending().expect("pending"), 0);
    let kept: Vec<_> = std::fs::read_dir(file.parent().expect("folder"))
        .expect("list")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|kept| kept.to_string_lossy().contains(".pre-v1-"))
        .collect();
    assert_eq!(kept.len(), 1);
    let archive = rusqlite::Connection::open(&kept[0]).expect("the copy opens");
    let draft_kept: String = archive
        .query_row("select draft from outbox where op_id = 'op'", [], |row| row.get(0))
        .expect("the queued edit is in the copy");
    assert!(draft_kept.contains("mine"));
    let generation = cache.generation().expect("generation");
    cache.set_access(generation, Access::Write).expect("access");
    cache.observe_memory_generation(1).expect("generation 1");
    cache.create(draft("new")).expect("the new cache takes writes");
    drop(cache);
    drop(writer);
    assert!(open(&dir).instance().expect("instance").is_some());
    assert_eq!(aside(), 1, "reopening keeps the new cache");
}

/// D89: two caches set aside in the same second never share a name.
#[test]
fn caches_set_aside_in_the_same_second_keep_their_own_copies() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = path(&dir);
    std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
    for _ in 0..2 {
        let db = connect(&file).expect("raw");
        db.execute_batch(EARLIER_LAYOUT).expect("earlier layout");
        db.execute(
            "insert into outbox (op_id, seq, note_id, kind, created_at) values ('op', 1, 'a', 'delete', 1)",
            [],
        )
        .expect("a queued delete");
        set_aside(db, &file, 1, 42).expect("set aside");
    }
    let mut kept: Vec<String> = std::fs::read_dir(file.parent().expect("folder"))
        .expect("list")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".pre-v1-"))
        .collect();
    kept.sort();
    assert_eq!(kept.len(), 2);
    assert!(kept[0].ends_with(".pre-v1-42") && kept[1].ends_with(".pre-v1-42-1"));
}

/// A cache whose path is not valid UTF-8 can't name its copy exactly: it is refused, and its queued edits stay.
#[cfg(unix)]
#[test]
fn a_cache_that_cant_be_copied_aside_exactly_keeps_its_queued_edits() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().expect("temp dir");
    let folder = dir.path().join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
    std::fs::create_dir_all(&folder).expect("folder");
    let file = folder.join("project.sqlite");
    let db = connect(&file).expect("raw");
    db.execute_batch(EARLIER_LAYOUT).expect("earlier layout");
    db.execute(
        "insert into outbox (op_id, seq, note_id, kind, created_at) values ('op', 1, 'a', 'delete', 1)",
        [],
    )
    .expect("a queued delete");
    drop(db);

    assert!(ProjectCache::open(&file).is_err());
    let db = connect(&file).expect("the old file is still there");
    let queued: i64 = db
        .query_row("select count(*) from outbox", [], |row| row.get(0))
        .expect("count");
    assert_eq!(queued, 1);
    let copies = std::fs::read_dir(&folder)
        .expect("list")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().as_bytes().windows(8).any(|w| w == b".pre-v1-"))
        .count();
    assert_eq!(copies, 0);
}

#[test]
fn signing_out_removes_every_project_cache_of_the_account() {
    let dir = tempfile::tempdir().expect("temp dir");
    let other = ProjectCache::path(dir.path(), "gateway|someone-else|org", "prj_1");
    drop(ProjectCache::open(&other).expect("open another account's cache"));
    let mut cache = synced(&dir);
    feed(&mut cache, &[upsert("a", 1, "secret")]);
    cache.create(draft("note")).expect("create");
    let tools = ProjectCache::open_existing(&path(&dir)).expect("open").expect("exists");
    let bound = tools.instance().expect("instance").expect("set");
    drop(cache);
    ProjectCache::remove_account(dir.path(), ACCOUNT).expect("remove");
    assert!(!path(&dir).exists());
    // A session that still has the file open shows nothing, and its instance is gone.
    assert!(bodies(&tools).is_empty());
    assert_eq!(tools.instance().expect("instance"), None);
    // A session's tools never make the file again.
    assert!(ProjectCache::open_existing(&path(&dir)).expect("open").is_none());
    assert!(!path(&dir).exists());
    assert!(other.exists(), "another account's cache stays");
    // Signing in again makes a new cache at the same path: one an old session can tell from the one it bound to.
    drop(synced(&dir));
    let reopened = ProjectCache::open_existing(&path(&dir)).expect("open").expect("exists");
    assert_ne!(reopened.instance().expect("instance"), Some(bound));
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
    let mut cache = synced(&dir);
    cache.reset().expect("reset");
    let generation = cache.generation().expect("generation");
    // Page 1 at head H; "b" is edited after H, so page 2 leaves it out (D61). Absence makes no tombstone.
    cache
        .apply_snapshot_page(generation, &[note("a", 1, "one")], "h", true, false)
        .expect("page 1");
    cache
        .apply_snapshot_page(generation, &[], "h", false, true)
        .expect("page 2");
    cache
        .apply_changes(generation, "h", &[upsert("b", 2, "edited")], "h2")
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
