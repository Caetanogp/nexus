//! Applying Gateway's snapshot and change feed, and what the cache shows with its queued edits on top.
//!
//! A first sync, a reset (410) and a new project memory generation each read a snapshot. Its pages and the changes
//! after it are staged apart from the cached notes. Only when the changes are caught up (`hasMore` false) does one
//! transaction swap them in, store the cursor and match the outbox to the result ([`ProjectCache::finish_catch_up`]).
//! Until then the old notes still show and nothing is sent, across a restart too.

use std::collections::{HashMap, HashSet};
use std::io;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use super::outbox::{self, OpKind, OpState, Seen};
use super::reconcile::{self, Reconciled};
use super::{BUSY, Change, ProjectCache, ProjectNote, Tombstone, json, sql};

/// The refusal code of the operations held when the person's access became read-only, the same as Gateway's.
pub const WRITE_FORBIDDEN: &str = "memory_write_forbidden";

/// What the signed-in person may do with a project's notes, as Gateway last said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Not known yet, lost, or memory is off: nothing is shown, held drafts included, and nothing is queued or sent.
    None,
    Read,
    Write,
}

/// Where a note shown from the cache stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SyncState {
    /// As Gateway last answered.
    Synced,
    /// An edit made here is waiting to reach Gateway. The note shows the edit.
    Pending,
    /// An edit made here was refused or is too old to send. The note shows Gateway's version; the draft waits in
    /// [`ProjectCache::review`].
    Review,
}

/// What [`ProjectCache::review_page`] read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewPage {
    pub access: Access,
    pub notes: Vec<NoteView>,
    pub review: Vec<Reviewed>,
}

/// An edit in review, with Gateway's version of its note as the same read saw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reviewed {
    pub op: super::outbox::Op,
    pub current: Option<ProjectNote>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteView {
    pub note: ProjectNote,
    pub state: SyncState,
    /// What this view shows, as an editor or an agent's edit passes it back to save on top of it
    /// ([`ProjectCache::edit_seen`]).
    pub seen: Seen,
}

/// What a sync pass reads next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NextRead {
    /// A snapshot, from its first page.
    Snapshot,
    /// The changes after a staged snapshot's cursor, to catch it up.
    CatchUp(String),
    /// The changes after the cursor.
    Changes(String),
}

impl ProjectCache {
    /// The cache's local generation. A sync pass reads it when it starts and passes it to each write: a reset, purge
    /// or removal in between moves it, so the pass's late answers write nothing ([`stale`]).
    pub fn generation(&self) -> io::Result<i64> {
        generation(&self.db)
    }

    /// The project memory generation Gateway last named. None before the first sync.
    pub fn memory_generation(&self) -> io::Result<Option<i64>> {
        Ok(meta(&self.db, "memory_generation")?.and_then(|value| value.parse().ok()))
    }

    /// The cursor of the cached notes. None while a snapshot is due or staged.
    pub fn cursor(&self) -> io::Result<Option<String>> {
        meta(&self.db, "cursor")
    }

    /// Whether a snapshot was ever caught up into this cache. A later reset of the cursor keeps it, since the notes
    /// it brought still show; losing access or removing the cache clears it.
    pub fn finished_a_sync(&self) -> io::Result<bool> {
        Ok(meta(&self.db, "synced")?.is_some())
    }

    /// What to read next.
    pub fn next_read(&self) -> io::Result<NextRead> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        if let Some(cursor) = meta(&tx, "cursor")? {
            return Ok(NextRead::Changes(cursor));
        }
        Ok(match meta(&tx, "stage_cursor")? {
            Some(cursor) => NextRead::CatchUp(cursor),
            None => NextRead::Snapshot,
        })
    }

    /// Stage one page of a snapshot. Every page must carry the first page's cursor (its view), else the snapshot is
    /// refused and starts over. The last page leaves the snapshot waiting for the changes after that cursor.
    pub fn apply_snapshot_page(
        &mut self,
        generation: i64,
        notes: &[ProjectNote],
        cursor: &str,
        first: bool,
        last: bool,
    ) -> io::Result<()> {
        let tx = self.write()?;
        current(&tx, generation)?;
        if meta(&tx, "cursor")?.is_some() {
            // A snapshot is read only when no cursor works; a live cursor means this page is from before that.
            return Err(stale());
        }
        if first {
            clear_stage(&tx)?;
            set_meta(&tx, "snapshot_cursor", cursor)?;
        } else if meta(&tx, "snapshot_cursor")?.as_deref() != Some(cursor) || meta(&tx, "stage_cursor")?.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The snapshot pages came from different views. Read the snapshot again.",
            ));
        }
        for note in notes {
            stage_change(
                &tx,
                &Change::Upsert {
                    note: Box::new(note.clone()),
                },
            )?;
        }
        if last {
            set_meta(&tx, "stage_cursor", cursor)?;
        }
        tx.commit().map_err(sql)
    }

    /// Apply a page of changes read after cursor `from`, and store `to`, in one transaction: to the cached notes, or
    /// to a staged snapshot that is catching up. A change whose revision is not higher than the one held is skipped,
    /// so applying a page twice changes nothing. A page read after another cursor than the one stored is late and
    /// writes nothing ([`stale`]). Returns how many changes took effect.
    pub fn apply_changes(&mut self, generation: i64, from: &str, changes: &[Change], to: &str) -> io::Result<usize> {
        let tx = self.write()?;
        current(&tx, generation)?;
        let mut applied = 0;
        if meta(&tx, "cursor")?.as_deref() == Some(from) {
            for change in changes {
                applied += usize::from(apply(&tx, change)?);
            }
            set_meta(&tx, "cursor", to)?;
        } else if meta(&tx, "cursor")?.is_none() && meta(&tx, "stage_cursor")?.as_deref() == Some(from) {
            for change in changes {
                applied += usize::from(stage_change(&tx, change)?);
            }
            set_meta(&tx, "stage_cursor", to)?;
        } else {
            return Err(stale());
        }
        tx.commit().map_err(sql)?;
        Ok(applied)
    }

    /// The changes after a staged snapshot are all read (`hasMore` false): swap the staged notes in, store the cursor
    /// and match the outbox to the result, in one transaction. None when no snapshot was waiting.
    pub fn finish_catch_up(&mut self, generation: i64) -> io::Result<Option<Reconciled>> {
        let clock = self.clock;
        let tx = self.write()?;
        current(&tx, generation)?;
        if meta(&tx, "cursor")?.is_some() {
            return Ok(None);
        }
        let Some(cursor) = meta(&tx, "stage_cursor")? else {
            return Ok(None);
        };
        let reconciled = swap_in(&tx, &cursor, clock())?;
        tx.commit().map_err(sql)?;
        Ok(Some(reconciled))
    }

    /// A whole snapshot and the changes read after it, at once (the cloud host's sync): the same as staging them and
    /// [`ProjectCache::finish_catch_up`], in one transaction. `cursor` is the one after the changes.
    pub fn apply_snapshot_then_changes(
        &mut self,
        generation: i64,
        notes: &[ProjectNote],
        changes: &[Change],
        cursor: &str,
    ) -> io::Result<Reconciled> {
        let clock = self.clock;
        let tx = self.write()?;
        current(&tx, generation)?;
        clear_stage(&tx)?;
        for note in notes {
            stage_change(
                &tx,
                &Change::Upsert {
                    note: Box::new(note.clone()),
                },
            )?;
        }
        for change in changes {
            stage_change(&tx, change)?;
        }
        let reconciled = swap_in(&tx, cursor, clock())?;
        tx.commit().map_err(sql)?;
        Ok(reconciled)
    }

    /// Gateway no longer covers the cursor: read a snapshot. The cached notes still show until it is caught up, and
    /// nothing is sent meanwhile.
    pub fn reset(&mut self) -> io::Result<()> {
        let tx = self.write()?;
        tx.execute("delete from meta where key = 'cursor'", []).map_err(sql)?;
        clear_stage(&tx)?;
        advance(&tx)?;
        tx.commit().map_err(sql)
    }

    /// Gateway answered 410 with reason `purged`: the project's notes were erased there, so their text leaves this
    /// computer now, not when a snapshot replaces it, which may never succeed. The next read is a snapshot. Access
    /// and the outbox stay, but nothing waiting is sent: each operation waits for the person, since IDs and revisions
    /// start over after a purge.
    pub fn reset_after_purge(&mut self) -> io::Result<usize> {
        let tx = self.write()?;
        forget_notes(&tx)?;
        tx.execute("delete from meta where key = 'cursor'", []).map_err(sql)?;
        let held = tx
            .execute(
                "update outbox set state = 'refused', refused = ?1 where state = 'pending'",
                [outbox::GENERATION_CHANGED],
            )
            .map_err(sql)?;
        advance(&tx)?;
        tx.commit().map_err(sql)?;
        Ok(held)
    }

    /// Forget the project's notes, cursor and access: the person lost read access, or the project is gone for them.
    /// The outbox stays, held until access returns or the project is removed from this computer, and Gateway checks
    /// each edit when it arrives. Tools then show nothing, held drafts included.
    pub fn purge_notes(&mut self) -> io::Result<()> {
        let tx = self.write()?;
        forget_notes(&tx)?;
        // The memory generation stays: drafts made before a purge of the project's notes are still void after it.
        tx.execute(
            "delete from meta where key not in ('memory_generation', 'instance')",
            [],
        )
        .map_err(sql)?;
        advance(&tx)?;
        tx.commit().map_err(sql)
    }

    /// What the person may do with the project's notes. Each tool call and each queued edit reads it in its own
    /// transaction, so a session that was running when access changed follows it at once.
    pub fn access(&self) -> io::Result<Access> {
        access(&self.db)
    }

    /// Store what Gateway said the person may do (`GET /memory`), as read by a sync pass that started at
    /// `generation`: an answer from before a purge can't bring access back. When it becomes read-only, the edits
    /// waiting to be sent go to review: Gateway would refuse them.
    pub fn set_access(&mut self, generation: i64, value: Access) -> io::Result<()> {
        self.set_access_marked(generation, value, false)
    }

    /// The project turned its memory off: no access, as [`Self::set_access`] with [`Access::None`] gives, and the
    /// sessions that can reach the cache say memory is off ([`Self::memory_off`]). The notes and the outbox stay for
    /// when it is on again; the next access Gateway gives ends it.
    pub fn set_memory_off(&mut self, generation: i64) -> io::Result<()> {
        self.set_access_marked(generation, Access::None, true)
    }

    /// Whether the project's memory is off now ([`Self::set_memory_off`]).
    pub fn memory_off(&self) -> io::Result<bool> {
        Ok(meta(&self.db, "memory_off")?.is_some())
    }

    fn set_access_marked(&mut self, generation: i64, value: Access, off: bool) -> io::Result<()> {
        let tx = self.write()?;
        current(&tx, generation)?;
        if off {
            set_meta(&tx, "memory_off", "1")?;
        } else {
            tx.execute("delete from meta where key = 'memory_off'", [])
                .map_err(sql)?;
        }
        set_meta(
            &tx,
            "access",
            match value {
                Access::None => "none",
                Access::Read => "read",
                Access::Write => "write",
            },
        )?;
        if value == Access::Read {
            tx.execute(
                "update outbox set state = 'refused', refused = ?1 where state = 'pending'",
                [WRITE_FORBIDDEN],
            )
            .map_err(sql)?;
        }
        tx.commit().map_err(sql)
    }

    /// The notes to show, newest edit first, with the outbox on top: a queued create or edit shows its draft as
    /// pending, a queued delete hides the note, and a note whose edit waits for review shows Gateway's version. A
    /// deleted note never shows, whatever is queued for it. Nothing shows without read access.
    pub fn notes(&self) -> io::Result<Vec<NoteView>> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        if access(&tx)? == Access::None {
            return Ok(Vec::new());
        }
        notes_in(&tx)
    }

    /// What the Memory page shows, read in one transaction: the notes, each edit in review with Gateway's version of
    /// its note (None when gone), and the access they were read under. None without read access: the page shows
    /// nothing, and the drafts stay in the outbox.
    pub fn review_page(&self) -> io::Result<Option<ReviewPage>> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        let access = access(&tx)?;
        if access == Access::None {
            return Ok(None);
        }
        let notes = notes_in(&tx)?;
        let mut review = Vec::new();
        for op in outbox::all(&tx)?.into_iter().filter(|op| op.state != OpState::Pending) {
            let current = tx
                .query_row("select note from notes where id = ?1", [&op.note_id], |row| {
                    row.get::<_, String>(0)
                })
                .optional()
                .map_err(sql)?
                .map(|text| serde_json::from_str::<ProjectNote>(&text))
                .transpose()
                .map_err(json)?;
            review.push(Reviewed { op, current });
        }
        Ok(Some(ReviewPage { access, notes, review }))
    }

    /// One note as [`ProjectCache::notes`] shows it.
    pub fn note(&self, id: &str) -> io::Result<Option<NoteView>> {
        Ok(self.notes()?.into_iter().find(|view| view.note.id == id))
    }
}

/// The notes to show, as [`ProjectCache::notes`] says, read in `tx`'s transaction.
fn notes_in(tx: &Connection) -> io::Result<Vec<NoteView>> {
    {
        let memory_generation = meta(tx, "memory_generation")?.and_then(|value| value.parse().ok());
        let seen = |revision, based_on_op| Seen {
            revision,
            memory_generation,
            based_on_op,
        };
        let mut shown: HashMap<String, NoteView> = HashMap::new();
        {
            let mut statement = tx.prepare("select note from notes").map_err(sql)?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0)).map_err(sql)?;
            for row in rows {
                let note: ProjectNote = serde_json::from_str(&row.map_err(sql)?).map_err(json)?;
                shown.insert(
                    note.id.clone(),
                    NoteView {
                        seen: seen(note.revision, None),
                        note,
                        state: SyncState::Synced,
                    },
                );
            }
        }
        let buried: HashSet<String> = {
            let mut statement = tx.prepare("select id from tombstones").map_err(sql)?;
            let rows = statement.query_map([], |row| row.get(0)).map_err(sql)?;
            rows.collect::<rusqlite::Result<_>>().map_err(sql)?
        };
        let mut fresh = Vec::new();
        for op in outbox::all(tx)? {
            if buried.contains(&op.note_id) {
                continue;
            }
            match (&op.state, op.kind) {
                (OpState::Pending, OpKind::Delete) => {
                    shown.remove(&op.note_id);
                }
                (OpState::Pending, OpKind::Create) => {
                    fresh.push(op.note_id.clone());
                    let note = op.draft.clone().unwrap_or_default().into_note(&op.note_id, 0);
                    shown.insert(
                        op.note_id.clone(),
                        NoteView {
                            note,
                            state: SyncState::Pending,
                            seen: seen(0, Some(op.op_id.clone())),
                        },
                    );
                }
                (OpState::Pending, OpKind::Edit) => {
                    // An edit of a note that is gone shows nothing: the delete wins.
                    if let (Some(view), Some(draft)) = (shown.get_mut(&op.note_id), &op.draft)
                        && view.state != SyncState::Review
                    {
                        view.note.title = draft.title.clone();
                        view.note.body = draft.body.clone();
                        view.note.tags = draft.tags.clone();
                        view.state = SyncState::Pending;
                        view.seen.based_on_op = Some(op.op_id.clone());
                    }
                }
                _ => {
                    if let Some(view) = shown.get_mut(&op.note_id) {
                        view.state = SyncState::Review;
                    }
                }
            }
        }
        let mut notes: Vec<NoteView> = shown.into_values().collect();
        notes.sort_by(|a, b| {
            let made_here = |view: &NoteView| fresh.iter().position(|id| *id == view.note.id);
            made_here(b)
                .cmp(&made_here(a))
                .then_with(|| b.note.updated_at.cmp(&a.note.updated_at))
                .then_with(|| a.note.id.cmp(&b.note.id))
        });
        Ok(notes)
    }
}

impl ProjectCache {
    /// A write transaction that takes the lock at once, so a session's tools and the app queue in turn.
    pub(super) fn write(&mut self) -> io::Result<Transaction<'_>> {
        if let Some(deadline) = self.deadline {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "The shared memory operation reached its time limit.",
                ));
            }
            self.db.busy_timeout(left.min(BUSY)).map_err(sql)?;
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        // The caller's deadline and write admission, under the write lock: an error drops the transaction unchanged.
        if let Some(guard) = &self.guard {
            guard()?;
        }
        Ok(tx)
    }
}

/// The error a write gets when the cache was reset, purged or removed since its sync pass started, or when a page
/// is late: it writes nothing.
pub fn stale() -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        "The project memory cache changed during this sync. Sync again.",
    )
}

/// Whether an error is [`stale`].
pub fn is_stale(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::Interrupted
}

pub(super) fn generation(db: &Connection) -> io::Result<i64> {
    db.query_row("select value from generation", [], |row| row.get(0))
        .map_err(sql)
}

pub(super) fn current(tx: &Connection, generation_read: i64) -> io::Result<()> {
    if generation(tx)? != generation_read {
        return Err(stale());
    }
    Ok(())
}

pub(super) fn advance(tx: &Connection) -> io::Result<()> {
    tx.execute("update generation set value = value + 1", []).map_err(sql)?;
    Ok(())
}

pub(super) fn access(db: &Connection) -> io::Result<Access> {
    Ok(match meta(db, "access")?.as_deref() {
        Some("write") => Access::Write,
        Some("read") => Access::Read,
        _ => Access::None,
    })
}

pub(super) fn meta(db: &Connection, key: &str) -> io::Result<Option<String>> {
    db.query_row("select value from meta where key = ?1", [key], |row| row.get(0))
        .optional()
        .map_err(sql)
}

pub(super) fn set_meta(tx: &Connection, key: &str, value: &str) -> io::Result<()> {
    tx.execute(
        "insert or replace into meta (key, value) values (?1, ?2)",
        params![key, value],
    )
    .map_err(sql)?;
    Ok(())
}

/// Drop the cached notes, tombstones and any staged snapshot.
pub(super) fn forget_notes(tx: &Connection) -> io::Result<()> {
    for table in ["notes", "tombstones"] {
        tx.execute(&format!("delete from {table}"), []).map_err(sql)?;
    }
    clear_stage(tx)
}

fn clear_stage(tx: &Connection) -> io::Result<()> {
    for statement in [
        "delete from stage_notes",
        "delete from stage_tombstones",
        "delete from meta where key in ('snapshot_cursor', 'stage_cursor')",
    ] {
        tx.execute(statement, []).map_err(sql)?;
    }
    Ok(())
}

/// The highest revision held for a note, live or deleted.
pub(super) fn held(tx: &Connection, id: &str) -> io::Result<Option<i64>> {
    tx.query_row(
        "select max(revision) from (select revision from notes where id = ?1 \
         union all select revision from tombstones where id = ?1)",
        [id],
        |row| row.get(0),
    )
    .map_err(sql)
}

/// Apply one change to the cached notes unless a revision as high is held. A delete is final for its ID. Returns
/// whether it changed the cache.
pub(super) fn apply(tx: &Connection, change: &Change) -> io::Result<bool> {
    let (id, revision) = key(change);
    if held(tx, id)?.is_some_and(|held| held >= revision) {
        return Ok(false);
    }
    match change {
        Change::Upsert { note } => {
            tx.execute(
                "insert or replace into notes (id, revision, note) values (?1, ?2, ?3)",
                params![note.id, note.revision, serde_json::to_string(note).map_err(json)?],
            )
            .map_err(sql)?;
        }
        Change::Delete { tombstone } => bury(tx, tombstone)?,
    }
    Ok(true)
}

/// Stage one snapshot note or catch-up change, with the same revision rule as [`apply`].
fn stage_change(tx: &Connection, change: &Change) -> io::Result<bool> {
    let (id, revision) = key(change);
    let staged: Option<i64> = tx
        .query_row(
            "select max(revision) from (select revision from stage_notes where id = ?1 \
             union all select revision from stage_tombstones where id = ?1)",
            [id],
            |row| row.get(0),
        )
        .map_err(sql)?;
    if staged.is_some_and(|staged| staged >= revision) {
        return Ok(false);
    }
    match change {
        Change::Upsert { note } => {
            tx.execute(
                "insert or replace into stage_notes (id, revision, note) values (?1, ?2, ?3)",
                params![note.id, note.revision, serde_json::to_string(note).map_err(json)?],
            )
            .map_err(sql)?;
        }
        Change::Delete { tombstone } => {
            tx.execute("delete from stage_notes where id = ?1", [&tombstone.id])
                .map_err(sql)?;
            tx.execute(
                "insert or replace into stage_tombstones (id, revision) values (?1, ?2)",
                params![tombstone.id, tombstone.revision],
            )
            .map_err(sql)?;
        }
    }
    Ok(true)
}

fn key(change: &Change) -> (&str, i64) {
    match change {
        Change::Upsert { note } => (&note.id, note.revision),
        Change::Delete { tombstone } => (&tombstone.id, tombstone.revision),
    }
}

/// Make the caught-up snapshot the cached notes: a note not in it leaves the cache (absence makes no tombstone),
/// reported deletes join the tombstones, and a deleted ID never comes back. Then store the cursor, clear the stage
/// and match the outbox to the result.
fn swap_in(tx: &Connection, cursor: &str, now: u64) -> io::Result<Reconciled> {
    for statement in [
        "insert into tombstones (id, revision) select id, revision from stage_tombstones where true \
         on conflict (id) do update set revision = max(revision, excluded.revision)",
        "delete from notes",
        "insert into notes (id, revision, note) select s.id, s.revision, s.note from stage_notes s \
         where not exists (select 1 from tombstones t where t.id = s.id)",
    ] {
        tx.execute(statement, []).map_err(sql)?;
    }
    clear_stage(tx)?;
    set_meta(tx, "cursor", cursor)?;
    set_meta(tx, "synced", "1")?;
    reconcile::after_snapshot(tx, now)
}

pub(super) fn bury(tx: &Connection, tombstone: &Tombstone) -> io::Result<()> {
    tx.execute("delete from notes where id = ?1", [&tombstone.id])
        .map_err(sql)?;
    tx.execute(
        "insert into tombstones (id, revision) values (?1, ?2) \
         on conflict (id) do update set revision = max(revision, excluded.revision)",
        params![tombstone.id, tombstone.revision],
    )
    .map_err(sql)?;
    Ok(())
}

pub(super) fn store_note(tx: &Connection, note: &ProjectNote) -> io::Result<()> {
    apply(
        tx,
        &Change::Upsert {
            note: Box::new(note.clone()),
        },
    )
    .map(|_| ())
}
