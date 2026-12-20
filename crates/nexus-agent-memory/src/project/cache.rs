//! Applying Gateway's snapshot and change feed, and what the cache shows with its queued edits on top.

use std::collections::HashMap;
use std::io;

use rusqlite::{OptionalExtension, Transaction, params};

use super::outbox::{self, OpKind, OpState};
use super::reconcile::{self, Reconciled};
use super::{Change, ProjectCache, ProjectNote, Tombstone, json, sql};

const CATCHING_UP: &str = "catching_up";

/// Whether a snapshot waits for the changes after it ([`ProjectCache::finish_catch_up`]).
pub(super) fn catching_up(db: &rusqlite::Connection) -> io::Result<bool> {
    let phase: Option<String> = db
        .query_row("select value from meta where key = 'phase'", [], |row| row.get(0))
        .optional()
        .map_err(sql)?;
    Ok(phase.as_deref() == Some(CATCHING_UP))
}

/// What the signed-in person may do with a project's notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Not known yet, or lost: nothing is shown.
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteView {
    pub note: ProjectNote,
    pub state: SyncState,
}

impl ProjectCache {
    /// The cache's generation. A sync pass reads it when it starts and passes it to each apply: a reset or purge in
    /// between moves it, so the pass's late answers write nothing ([`stale`]).
    pub fn generation(&self) -> io::Result<i64> {
        self.db
            .query_row("select value from generation", [], |row| row.get(0))
            .map_err(sql)
    }

    /// The cursor to read changes after. None: read a snapshot first.
    pub fn cursor(&self) -> io::Result<Option<String>> {
        self.meta("cursor")
    }

    /// Apply one page of a snapshot. The first page starts it; the last one replaces the cached notes with the
    /// snapshot's and stores its cursor in one transaction, and returns true. Every page must carry the first page's
    /// cursor, else the snapshot is refused and starts over.
    ///
    /// The snapshot leaves out notes changed after its view, so the outbox is matched to it only once the changes
    /// after it are read ([`ProjectCache::finish_catch_up`]). Until then nothing is sent, across a restart too.
    pub fn apply_snapshot_page(
        &mut self,
        generation: i64,
        notes: &[ProjectNote],
        cursor: &str,
        first: bool,
        last: bool,
    ) -> io::Result<bool> {
        let tx = self.db.transaction().map_err(sql)?;
        current(&tx, generation)?;
        if first {
            tx.execute("delete from snapshot_stage", []).map_err(sql)?;
            set_meta(&tx, "snapshot_cursor", cursor)?;
        } else {
            let started: Option<String> = tx
                .query_row("select value from meta where key = 'snapshot_cursor'", [], |row| {
                    row.get(0)
                })
                .optional()
                .map_err(sql)?;
            if started.as_deref() != Some(cursor) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "The snapshot pages came from different views. Read the snapshot again.",
                ));
            }
        }
        stage(&tx, notes)?;
        if !last {
            tx.commit().map_err(sql)?;
            return Ok(false);
        }
        swap_in(&tx)?;
        set_meta(&tx, "cursor", cursor)?;
        set_meta(&tx, "phase", CATCHING_UP)?;
        tx.commit().map_err(sql)?;
        Ok(true)
    }

    /// The changes after a snapshot are all read (`hasMore` false): match the outbox to the notes now held and let it
    /// send again, in one transaction. None when no snapshot waited for it.
    pub fn finish_catch_up(&mut self, generation: i64) -> io::Result<Option<Reconciled>> {
        let clock = self.clock;
        let tx = self.db.transaction().map_err(sql)?;
        current(&tx, generation)?;
        if !catching_up(&tx)? {
            return Ok(None);
        }
        let reconciled = reconcile::after_snapshot(&tx, clock())?;
        tx.execute("delete from meta where key = 'phase'", []).map_err(sql)?;
        tx.commit().map_err(sql)?;
        Ok(Some(reconciled))
    }

    /// What the person may do with the project's notes, as Gateway last said. Tools check it at every call, so a
    /// session that was running when access changed follows it.
    pub fn access(&self) -> io::Result<Access> {
        Ok(match self.meta("access")?.as_deref() {
            Some("write") => Access::Write,
            Some("read") => Access::Read,
            _ => Access::None,
        })
    }

    pub fn set_access(&mut self, access: Access) -> io::Result<()> {
        let value = match access {
            Access::None => "none",
            Access::Read => "read",
            Access::Write => "write",
        };
        self.db
            .execute(
                "insert or replace into meta (key, value) values ('access', ?1)",
                [value],
            )
            .map_err(sql)?;
        Ok(())
    }

    /// Replace the cached notes with a whole snapshot, apply the changes read after it and store `cursor`, the cursor
    /// after those changes, in one transaction.
    pub fn apply_snapshot_then_changes(
        &mut self,
        generation: i64,
        notes: &[ProjectNote],
        changes: &[Change],
        cursor: &str,
    ) -> io::Result<Reconciled> {
        let clock = self.clock;
        let tx = self.db.transaction().map_err(sql)?;
        current(&tx, generation)?;
        tx.execute("delete from snapshot_stage", []).map_err(sql)?;
        stage(&tx, notes)?;
        swap_in(&tx)?;
        for change in changes {
            apply(&tx, change)?;
        }
        set_meta(&tx, "cursor", cursor)?;
        let reconciled = reconcile::after_snapshot(&tx, clock())?;
        tx.commit().map_err(sql)?;
        Ok(reconciled)
    }

    /// Apply a page of the change feed and store the cursor after it, in one transaction. A change whose revision is
    /// not higher than the one held is skipped, so applying a page twice changes nothing. Returns how many changed
    /// the cache.
    pub fn apply_changes(&mut self, generation: i64, changes: &[Change], cursor: &str) -> io::Result<usize> {
        let tx = self.db.transaction().map_err(sql)?;
        current(&tx, generation)?;
        let mut applied = 0;
        for change in changes {
            applied += usize::from(apply(&tx, change)?);
        }
        set_meta(&tx, "cursor", cursor)?;
        tx.commit().map_err(sql)?;
        Ok(applied)
    }

    /// Gateway no longer covers the cursor: the next read is a snapshot. The cached notes stay until it replaces
    /// them.
    pub fn reset(&mut self) -> io::Result<()> {
        let tx = self.db.transaction().map_err(sql)?;
        tx.execute(
            "delete from meta where key in ('cursor', 'snapshot_cursor', 'phase')",
            [],
        )
        .map_err(sql)?;
        tx.execute("delete from snapshot_stage", []).map_err(sql)?;
        advance(&tx)?;
        tx.commit().map_err(sql)
    }

    /// Forget the project's notes, cursor and access: the person lost read access. The outbox stays, held until
    /// access returns or the project is removed, and Gateway checks each edit when it arrives. Tools then show
    /// nothing, the held drafts included ([`ProjectCache::access`]).
    pub fn purge_notes(&mut self) -> io::Result<()> {
        let tx = self.db.transaction().map_err(sql)?;
        for table in ["notes", "tombstones", "snapshot_stage"] {
            tx.execute(&format!("delete from {table}"), []).map_err(sql)?;
        }
        // The memory generation stays: drafts made before a purge of the project's notes are still void after it.
        tx.execute("delete from meta where key != 'memory_generation'", [])
            .map_err(sql)?;
        advance(&tx)?;
        tx.commit().map_err(sql)
    }

    /// The notes to show, newest edit first, with the outbox on top: a queued create or edit shows its draft as
    /// pending, a queued delete hides the note, and a note whose edit waits for review shows Gateway's version.
    pub fn notes(&self) -> io::Result<Vec<NoteView>> {
        let mut shown: HashMap<String, NoteView> = HashMap::new();
        let mut statement = self.db.prepare("select note from notes").map_err(sql)?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0)).map_err(sql)?;
        for row in rows {
            let note: ProjectNote = serde_json::from_str(&row.map_err(sql)?).map_err(json)?;
            shown.insert(
                note.id.clone(),
                NoteView {
                    note,
                    state: SyncState::Synced,
                },
            );
        }
        let mut pending_order = Vec::new();
        for op in outbox::all(&self.db)? {
            match (&op.state, op.kind) {
                (OpState::Pending, OpKind::Delete) => {
                    shown.remove(&op.note_id);
                }
                (OpState::Pending, OpKind::Create) => {
                    let draft = op.draft.clone().unwrap_or_default();
                    pending_order.push(op.note_id.clone());
                    shown.insert(
                        op.note_id.clone(),
                        NoteView {
                            note: draft.into_note(&op.note_id, 0),
                            state: SyncState::Pending,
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
            let fresh = |view: &NoteView| pending_order.iter().position(|id| *id == view.note.id);
            fresh(b)
                .cmp(&fresh(a))
                .then_with(|| b.note.updated_at.cmp(&a.note.updated_at))
                .then_with(|| a.note.id.cmp(&b.note.id))
        });
        Ok(notes)
    }

    /// One note as [`ProjectCache::notes`] shows it.
    pub fn note(&self, id: &str) -> io::Result<Option<NoteView>> {
        Ok(self.notes()?.into_iter().find(|view| view.note.id == id))
    }
}

/// The highest revision held for a note, live or deleted.
pub(super) fn held(tx: &rusqlite::Connection, id: &str) -> io::Result<Option<i64>> {
    tx.query_row(
        "select max(revision) from (select revision from notes where id = ?1 \
         union all select revision from tombstones where id = ?1)",
        [id],
        |row| row.get(0),
    )
    .map_err(sql)
}

/// Apply one change unless a revision as high is already held. Returns whether it changed the cache.
pub(super) fn apply(tx: &Transaction<'_>, change: &Change) -> io::Result<bool> {
    let (id, revision) = match change {
        Change::Upsert { note } => (&note.id, note.revision),
        Change::Delete { tombstone } => (&tombstone.id, tombstone.revision),
    };
    if held(tx, id)?.is_some_and(|held| held >= revision) {
        return Ok(false);
    }
    match change {
        Change::Upsert { note } => upsert(tx, note)?,
        Change::Delete { tombstone } => bury(tx, tombstone)?,
    }
    Ok(true)
}

fn upsert(tx: &Transaction<'_>, note: &ProjectNote) -> io::Result<()> {
    tx.execute(
        "insert or replace into notes (id, revision, note) values (?1, ?2, ?3)",
        params![note.id, note.revision, serde_json::to_string(note).map_err(json)?],
    )
    .map_err(sql)?;
    Ok(())
}

pub(super) fn bury(tx: &Transaction<'_>, tombstone: &Tombstone) -> io::Result<()> {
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

pub(super) fn store_note(tx: &Transaction<'_>, note: &ProjectNote) -> io::Result<()> {
    if held(tx, &note.id)?.is_some_and(|held| held >= note.revision) {
        return Ok(());
    }
    upsert(tx, note)
}

/// The error a sync pass gets when the cache was reset or purged since it started: it writes nothing.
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

pub(super) fn current(tx: &Transaction<'_>, generation: i64) -> io::Result<()> {
    let now: i64 = tx
        .query_row("select value from generation", [], |row| row.get(0))
        .map_err(sql)?;
    if now != generation {
        return Err(stale());
    }
    Ok(())
}

fn advance(tx: &Transaction<'_>) -> io::Result<()> {
    tx.execute("update generation set value = value + 1", []).map_err(sql)?;
    Ok(())
}

fn stage(tx: &Transaction<'_>, notes: &[ProjectNote]) -> io::Result<()> {
    for note in notes {
        tx.execute(
            "insert or replace into snapshot_stage (id, revision, note) values (?1, ?2, ?3)",
            params![note.id, note.revision, serde_json::to_string(note).map_err(json)?],
        )
        .map_err(sql)?;
    }
    Ok(())
}

/// Make the staged snapshot the cached notes: a note not in it leaves the cache (a note made after the snapshot's
/// view comes back with the changes after it). For a note in both, a revision held here that is newer than the
/// snapshot's, such as an edit of ours that Gateway answered after the view, stays, and a newer delete wins.
fn swap_in(tx: &Transaction<'_>) -> io::Result<()> {
    for statement in [
        "delete from notes where id not in (select id from snapshot_stage)",
        "insert or replace into notes (id, revision, note) select s.id, s.revision, s.note from snapshot_stage s \
         where not exists (select 1 from notes n where n.id = s.id and n.revision >= s.revision) \
         and not exists (select 1 from tombstones t where t.id = s.id and t.revision >= s.revision)",
        "delete from snapshot_stage",
        "delete from meta where key = 'snapshot_cursor'",
    ] {
        tx.execute(statement, []).map_err(sql)?;
    }
    Ok(())
}

fn set_meta(tx: &Transaction<'_>, key: &str, value: &str) -> io::Result<()> {
    tx.execute(
        "insert or replace into meta (key, value) values (?1, ?2)",
        params![key, value],
    )
    .map_err(sql)?;
    Ok(())
}
