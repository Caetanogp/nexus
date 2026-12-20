//! The outbox: edits made here, kept until Gateway answers them.
//!
//! Each edit is an operation with its own ID (its `Idempotency-Key`) and, for an edit or delete, the revision it was
//! based on (its `If-Match`). Operations on one note go out one at a time, in order. An edit made while an earlier
//! one is unsent joins it; one made while an earlier one is out waits for its answer and takes the revision it made.
//! A retry sends the same ID and body, so a lost answer is replayed by Gateway and never applied twice.

use std::io;

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::cache::{bury, catching_up, current, held, store_note};
use super::{ProjectCache, ProjectNote, Tombstone, json, sql};

/// An operation is never sent once it is this old: Gateway keeps its receipt for 30 days, so a retry after that
/// could be applied twice. It waits for the person instead, and a fresh action makes a new operation.
pub const SEND_WINDOW_SECS: u64 = 29 * 24 * 60 * 60;

/// The refusal code of an operation voided by a purge of the project's notes ([`ProjectCache::observe_memory_generation`]),
/// the same as Gateway's.
pub const GENERATION_CHANGED: &str = "memory_generation_changed";

/// What a create or edit sends.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// A copied local note's stable source ID (`importSource`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_source: Option<String>,
}

impl Draft {
    pub(super) fn into_note(self, id: &str, revision: i64) -> ProjectNote {
        ProjectNote {
            id: id.to_owned(),
            revision,
            title: self.title,
            body: self.body,
            tags: self.tags,
            created_at: String::new(),
            updated_at: String::new(),
            created_by: None,
            updated_by: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpKind {
    Create,
    Edit,
    Delete,
}

impl OpKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Edit => "edit",
            Self::Delete => "delete",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "create" => Self::Create,
            "edit" => Self::Edit,
            _ => Self::Delete,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpState {
    /// Waiting to be sent, or sent with no answer yet.
    Pending,
    /// Gateway refused it: the note changed (`revision`) or was deleted. The draft waits for the person.
    Conflict { revision: Option<i64>, deleted: bool },
    /// Too old to send ([`SEND_WINDOW_SECS`]). The draft waits for the person.
    Expired,
    /// Gateway refused it for another reason, by code (no write access, an invalid note). The draft waits.
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Op {
    /// The `Idempotency-Key`.
    pub op_id: String,
    pub note_id: String,
    pub kind: OpKind,
    /// The revision an edit or delete was based on, its `If-Match`. None while an earlier operation on the note waits
    /// for its answer.
    pub base_revision: Option<i64>,
    pub draft: Option<Draft>,
    pub state: OpState,
    /// Seconds since the Unix epoch.
    pub created_at: u64,
    pub attempts: u32,
    /// The project memory generation it was made under, sent as `Nexus-Memory-Generation`. None before the first
    /// sync told this computer one.
    pub memory_generation: Option<i64>,
}

/// Gateway's answer to an operation, as the app reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A create or edit committed at `revision`. A replayed answer carries no note: the draft stands for it.
    Saved {
        revision: i64,
        note: Option<Box<ProjectNote>>,
    },
    /// A delete committed.
    Deleted { revision: i64 },
    /// A create's ID is taken (`note_exists`): an earlier send of it committed, or the note was deleted since.
    Exists { revision: i64, deleted: bool },
    /// The base revision is stale (`version_mismatch`) or the note is gone (`note_deleted`, `note_not_found`).
    Conflict { revision: Option<i64>, deleted: bool },
    /// Another refusal, by code.
    Refused(String),
}

impl ProjectCache {
    /// Queue a new note. Returns the operation; its `note_id` is the note's ID.
    pub fn create(&mut self, draft: Draft) -> io::Result<Op> {
        let note = Uuid::new_v4().to_string();
        let op = Uuid::new_v4().to_string();
        self.create_with_ids(&note, &op, draft)?
            .ok_or_else(|| io::Error::other("A new note ID was already taken."))
    }

    /// Queue a note with IDs the caller derived from a stable source, so a retried copy makes no second note. None:
    /// that operation is already queued, or the note is already here.
    pub fn create_with_ids(&mut self, note_id: &str, op_id: &str, draft: Draft) -> io::Result<Option<Op>> {
        let now = (self.clock)();
        let tx = self.write()?;
        let queued: Option<String> = tx
            .query_row(
                "select op_id from outbox where op_id = ?1 or note_id = ?2",
                [op_id, note_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)?;
        if queued.is_some() || known(&tx, op_id)? || held(&tx, note_id)?.is_some() {
            return Ok(None);
        }
        let op = Op {
            op_id: op_id.to_owned(),
            note_id: note_id.to_owned(),
            kind: OpKind::Create,
            base_revision: None,
            draft: Some(draft),
            state: OpState::Pending,
            created_at: now,
            attempts: 0,
            memory_generation: None,
        };
        let op = insert(&tx, op)?;
        tx.commit().map_err(sql)?;
        Ok(Some(op))
    }

    /// Queue an edit of a note shown here. An edit not yet sent takes the new draft instead.
    pub fn edit(&mut self, note_id: &str, draft: Draft) -> io::Result<Op> {
        self.change(note_id, OpKind::Edit, Some(draft), None, None)?
            .ok_or_else(not_found)
    }

    /// Queue an edit under an operation ID the caller derived from a stable source (a cloud session's relayed
    /// write), so a second delivery of it queues nothing. None: it was queued or answered already.
    pub fn edit_as(&mut self, note_id: &str, op_id: &str, draft: Draft) -> io::Result<Option<Op>> {
        self.change(note_id, OpKind::Edit, Some(draft), Some(op_id), None)
    }

    /// Queue a delete of a note shown here; the note hides at once. None: the note was only queued here, so the
    /// delete cancelled it and nothing goes to Gateway.
    pub fn delete(&mut self, note_id: &str) -> io::Result<Option<Op>> {
        self.change(note_id, OpKind::Delete, None, None, None)
    }

    /// [`ProjectCache::delete`] under a stable operation ID, as [`ProjectCache::edit_as`].
    pub fn delete_as(&mut self, note_id: &str, op_id: &str) -> io::Result<Option<Op>> {
        self.change(note_id, OpKind::Delete, None, Some(op_id), None)
    }

    /// An edit made in an editor that showed revision `seen`: it is sent on that revision, so if the note moved on
    /// while the editor was open, Gateway refuses it and the draft waits for review, never overwriting the newer one.
    pub fn edit_seen(&mut self, note_id: &str, seen: i64, draft: Draft) -> io::Result<Op> {
        self.change(note_id, OpKind::Edit, Some(draft), None, Some(seen))?
            .ok_or_else(not_found)
    }

    /// A delete confirmed on revision `seen`, as [`ProjectCache::edit_seen`].
    pub fn delete_seen(&mut self, note_id: &str, seen: i64) -> io::Result<Option<Op>> {
        self.change(note_id, OpKind::Delete, None, None, Some(seen))
    }

    fn change(
        &mut self,
        note_id: &str,
        kind: OpKind,
        draft: Option<Draft>,
        fixed: Option<&str>,
        seen: Option<i64>,
    ) -> io::Result<Option<Op>> {
        let now = (self.clock)();
        let tx = self.write()?;
        if let Some(op_id) = fixed
            && known(&tx, op_id)?
        {
            return Ok(None);
        }
        let last = last_op(&tx, note_id)?;
        let pending_create = last
            .as_ref()
            .is_some_and(|op| op.kind == OpKind::Create && op.state == OpState::Pending);
        if live_revision(&tx, note_id)?.is_none() && !pending_create {
            return Err(not_found());
        }
        let op = match (last, fixed) {
            (Some(op), _) if op.state == OpState::Pending && op.kind == OpKind::Delete => {
                if kind == OpKind::Edit {
                    return Err(not_found());
                }
                Some(op)
            }
            // An operation with its own ID never joins another, so its ID stays the one Gateway sees.
            (Some(op), None) if op.state == OpState::Pending && op.attempts == 0 => {
                Some(join(&tx, op, kind, draft)?).flatten()
            }
            (Some(_), _) => Some(insert(&tx, with_id(new_op(note_id, kind, None, draft, now), fixed))?),
            (None, _) => {
                let base = seen.or(live_revision(&tx, note_id)?);
                Some(insert(&tx, with_id(new_op(note_id, kind, base, draft, now), fixed))?)
            }
        };
        tx.commit().map_err(sql)?;
        Ok(op)
    }

    /// The operations to send now, and count each as an attempt: per note, its first operation, when it is pending
    /// and knows its base revision. One older than [`SEND_WINDOW_SECS`] moves to review instead.
    pub fn claim_next(&mut self) -> io::Result<Vec<Op>> {
        let now = (self.clock)();
        let tx = self.write()?;
        if catching_up(&tx)? {
            return Ok(Vec::new());
        }
        let mut seen = std::collections::HashSet::new();
        let mut claimed = Vec::new();
        for mut op in all(&tx)? {
            if !seen.insert(op.note_id.clone()) || op.state != OpState::Pending {
                continue;
            }
            if now.saturating_sub(op.created_at) > SEND_WINDOW_SECS {
                op.state = OpState::Expired;
                update(&tx, &op)?;
                continue;
            }
            if op.kind == OpKind::Create || op.base_revision.is_some() {
                op.attempts += 1;
                update(&tx, &op)?;
                claimed.push(op);
            }
        }
        tx.commit().map_err(sql)?;
        Ok(claimed)
    }

    /// Record Gateway's answer to an operation. A commit updates the cache and leaves the outbox in the same
    /// transaction. Unknown operations are ignored, so a late answer is harmless, and so is one from a sync pass
    /// older than a reset or purge ([`ProjectCache::generation`]): it writes nothing.
    pub fn settle(&mut self, generation: i64, op_id: &str, outcome: Outcome) -> io::Result<()> {
        let now = (self.clock)();
        let tx = self.write()?;
        current(&tx, generation)?;
        let Some(mut op) = one(&tx, op_id)? else {
            return Ok(());
        };
        let note_id = op.note_id.clone();
        match outcome {
            Outcome::Saved { revision, note } => {
                // A replayed answer has no note: the feed brings Gateway's version at that revision. Until then the
                // cache keeps what it held; no note is made up here.
                if let Some(note) = note {
                    store_note(&tx, &note)?;
                }
                remove(&tx, op_id)?;
                rebase(&tx, &note_id, revision)?;
            }
            Outcome::Deleted { revision } => {
                gone(&tx, &op, Some(revision))?;
            }
            Outcome::Conflict {
                revision,
                deleted: true,
            } if op.kind == OpKind::Delete => {
                // Deleted already: the delete stands.
                gone(&tx, &op, revision)?;
            }
            Outcome::Exists {
                revision,
                deleted: true,
            } => {
                // An earlier send committed and the note was deleted since: the person's draft waits for review.
                bury(
                    &tx,
                    &Tombstone {
                        id: note_id.clone(),
                        revision,
                    },
                )?;
                op.state = OpState::Conflict {
                    revision: Some(revision),
                    deleted: true,
                };
                update(&tx, &op)?;
                to_review_after_delete(&tx, &note_id)?;
            }
            Outcome::Exists {
                revision,
                deleted: false,
            } => {
                // An earlier send committed; the feed brings the note.
                remove(&tx, op_id)?;
                rebase(&tx, &note_id, revision)?;
            }
            Outcome::Conflict { revision, deleted } => {
                op.state = OpState::Conflict { revision, deleted };
                update(&tx, &op)?;
            }
            Outcome::Refused(code) => {
                op.state = OpState::Refused(code);
                update(&tx, &op)?;
            }
        }
        if one(&tx, op_id)?.is_none() {
            settled(&tx, op_id, now)?;
        }
        tx.commit().map_err(sql)
    }

    /// The operations that wait for the person: conflicts, expired and refused ones, oldest first.
    pub fn review(&self) -> io::Result<Vec<Op>> {
        Ok(all(&self.db)?
            .into_iter()
            .filter(|op| op.state != OpState::Pending)
            .collect())
    }

    /// How many operations wait to be sent.
    pub fn pending(&self) -> io::Result<usize> {
        self.db
            .query_row("select count(*) from outbox where state = 'pending'", [], |row| {
                row.get::<_, i64>(0)
            })
            .map(|count| usize::try_from(count).unwrap_or_default())
            .map_err(sql)
    }

    /// The person keeps their draft: send it again as a new operation, on the note's current revision. A draft for a
    /// note that is gone becomes a new note, since an edit never brings a deleted note back.
    pub fn keep_mine(&mut self, op_id: &str) -> io::Result<Option<Op>> {
        let now = (self.clock)();
        let tx = self.write()?;
        let Some(mut op) = one(&tx, op_id)? else {
            return Ok(None);
        };
        // A new operation in the old one's place, so operations queued after it still wait for it.
        let fresh = Uuid::new_v4().to_string();
        tx.execute("update outbox set op_id = ?2 where op_id = ?1", [op_id, fresh.as_str()])
            .map_err(sql)?;
        let was = op.state.clone();
        op.op_id = fresh;
        op.state = OpState::Pending;
        op.attempts = 0;
        op.created_at = now;
        op.memory_generation = memory_generation(&tx)?;
        match was {
            OpState::Conflict { deleted: true, .. } if op.kind != OpKind::Delete => {
                op.kind = OpKind::Create;
                op.note_id = Uuid::new_v4().to_string();
                op.base_revision = None;
            }
            OpState::Conflict { revision, .. } if op.kind != OpKind::Create => {
                op.base_revision = revision.or(live_revision(&tx, &op.note_id)?);
            }
            _ => {}
        }
        update(&tx, &op)?;
        tx.commit().map_err(sql)?;
        Ok(Some(op))
    }

    /// The person drops their draft. Later edits of the note wait for review; with a create gone, they go too.
    pub fn discard(&mut self, op_id: &str) -> io::Result<()> {
        let tx = self.write()?;
        let Some(op) = one(&tx, op_id)? else {
            return Ok(());
        };
        remove(&tx, op_id)?;
        if op.kind == OpKind::Create && held(&tx, &op.note_id)?.is_none() {
            tx.execute("delete from outbox where note_id = ?1", [&op.note_id])
                .map_err(sql)?;
        } else if let Some(revision) = live_revision(&tx, &op.note_id)? {
            // Edits queued after the dropped one were written on top of it: they wait for the person too, rather
            // than land on a revision they never saw.
            tx.execute(
                "update outbox set state = 'conflict', conflict_revision = ?2, conflict_deleted = 0 \
                 where note_id = ?1 and state = 'pending' and base_revision is null",
                rusqlite::params![op.note_id, revision],
            )
            .map_err(sql)?;
        } else {
            to_review_after_delete(&tx, &op.note_id)?;
        }
        tx.commit().map_err(sql)
    }

    /// Gateway answered with project memory generation `generation` (snapshot, changes, the memory state). A higher
    /// one means the project's notes were purged: operations made under an older generation are void. They are never
    /// sent again, and their drafts wait for the person (`memory_generation_changed`). Returns how many it voided.
    pub fn observe_memory_generation(&mut self, generation: i64) -> io::Result<usize> {
        let tx = self.write()?;
        let voided = tx
            .execute(
                "update outbox set state = 'refused', refused = ?2 \
                 where state = 'pending' and memory_generation is not null and memory_generation < ?1",
                rusqlite::params![generation, GENERATION_CHANGED],
            )
            .map_err(sql)?;
        // Operations made before this computer knew a generation belong to the first one it learns.
        tx.execute(
            "update outbox set memory_generation = ?1 where memory_generation is null",
            [generation],
        )
        .map_err(sql)?;
        tx.execute(
            "insert into meta (key, value) values ('memory_generation', ?1) \
             on conflict (key) do update set value = max(cast(value as integer), cast(excluded.value as integer))",
            [generation.to_string()],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
        Ok(voided)
    }

    /// A write transaction that takes the lock at once, so a session's tools and the app queue in turn.
    fn write(&mut self) -> io::Result<Transaction<'_>> {
        self.db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)
    }
}

/// Fold a new edit or delete into an operation not yet sent. None: a delete cancelled a create never sent.
fn join(tx: &Transaction<'_>, mut op: Op, kind: OpKind, draft: Option<Draft>) -> io::Result<Option<Op>> {
    match (op.kind, kind) {
        (OpKind::Create, OpKind::Delete) => {
            tx.execute("delete from outbox where note_id = ?1", [&op.note_id])
                .map_err(sql)?;
            return Ok(None);
        }
        (_, OpKind::Delete) => {
            op.kind = OpKind::Delete;
            op.draft = None;
        }
        _ => op.draft = draft,
    }
    update(tx, &op)?;
    Ok(Some(op))
}

fn with_id(mut op: Op, fixed: Option<&str>) -> Op {
    if let Some(op_id) = fixed {
        op.op_id = op_id.to_owned();
    }
    op
}

/// Whether an operation ID is queued, or was answered within the offline window ([`settled`]).
fn known(tx: &Connection, op_id: &str) -> io::Result<bool> {
    tx.query_row(
        "select exists (select 1 from outbox where op_id = ?1) or exists (select 1 from settled where op_id = ?1)",
        [op_id],
        |row| row.get(0),
    )
    .map_err(sql)
}

/// Remember an answered operation, so a second delivery of a relayed write or a retried copy queues nothing. Kept as
/// long as Gateway keeps its receipt.
fn settled(tx: &Transaction<'_>, op_id: &str, now: u64) -> io::Result<()> {
    let now = i64::try_from(now).unwrap_or(i64::MAX);
    tx.execute(
        "insert or replace into settled (op_id, at) values (?1, ?2)",
        rusqlite::params![op_id, now],
    )
    .map_err(sql)?;
    tx.execute(
        "delete from settled where at < ?1",
        [now.saturating_sub(super::OFFLINE_WINDOW_SECS as i64)],
    )
    .map_err(sql)?;
    Ok(())
}

fn not_found() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "That project note was not found.")
}

fn new_op(note_id: &str, kind: OpKind, base: Option<i64>, draft: Option<Draft>, now: u64) -> Op {
    Op {
        op_id: Uuid::new_v4().to_string(),
        note_id: note_id.to_owned(),
        kind,
        base_revision: base,
        draft,
        state: OpState::Pending,
        created_at: now,
        attempts: 0,
        memory_generation: None,
    }
}

/// The note's revision when it is live here.
fn live_revision(tx: &Connection, note_id: &str) -> io::Result<Option<i64>> {
    tx.query_row("select revision from notes where id = ?1", [note_id], |row| row.get(0))
        .optional()
        .map_err(sql)
}

/// The note is deleted: drop the operation, keep the tombstone, and send what came after it to review.
fn gone(tx: &Transaction<'_>, op: &Op, revision: Option<i64>) -> io::Result<()> {
    remove(tx, &op.op_id)?;
    match revision {
        Some(revision) => bury(
            tx,
            &Tombstone {
                id: op.note_id.clone(),
                revision,
            },
        )?,
        None => {
            tx.execute("delete from notes where id = ?1", [&op.note_id])
                .map_err(sql)?;
        }
    }
    to_review_after_delete(tx, &op.note_id)
}

/// Give waiting operations on a note the revision the one before them made.
fn rebase(tx: &Transaction<'_>, note_id: &str, revision: i64) -> io::Result<()> {
    tx.execute(
        "update outbox set base_revision = ?2 where note_id = ?1 and base_revision is null and kind != 'create'",
        params![note_id, revision],
    )
    .map_err(sql)?;
    Ok(())
}

/// The note is gone: waiting edits can't apply (an edit never brings a note back), so they go to review; waiting
/// deletes are done.
pub(super) fn to_review_after_delete(tx: &Transaction<'_>, note_id: &str) -> io::Result<()> {
    tx.execute(
        "delete from outbox where note_id = ?1 and kind = 'delete' and state = 'pending'",
        [note_id],
    )
    .map_err(sql)?;
    tx.execute(
        "update outbox set state = 'conflict', conflict_revision = null, conflict_deleted = 1 \
         where note_id = ?1 and kind = 'edit' and state = 'pending'",
        [note_id],
    )
    .map_err(sql)?;
    Ok(())
}

fn last_op(tx: &Connection, note_id: &str) -> io::Result<Option<Op>> {
    tx.query_row(
        &format!("select {COLUMNS} from outbox where note_id = ?1 order by seq desc limit 1"),
        [note_id],
        read,
    )
    .optional()
    .map_err(sql)
}

fn one(tx: &Connection, op_id: &str) -> io::Result<Option<Op>> {
    tx.query_row(&format!("select {COLUMNS} from outbox where op_id = ?1"), [op_id], read)
        .optional()
        .map_err(sql)
}

/// Every operation, in the order they were made.
pub(super) fn all(db: &Connection) -> io::Result<Vec<Op>> {
    let mut statement = db
        .prepare(&format!("select {COLUMNS} from outbox order by seq"))
        .map_err(sql)?;
    let rows = statement.query_map([], read).map_err(sql)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sql)
}

const COLUMNS: &str = "op_id, note_id, kind, base_revision, draft, state, conflict_revision, conflict_deleted, \
     refused, created_at, attempts, memory_generation";

fn read(row: &Row<'_>) -> rusqlite::Result<Op> {
    let draft: Option<String> = row.get(4)?;
    let state: String = row.get(5)?;
    let state = match state.as_str() {
        "conflict" => OpState::Conflict {
            revision: row.get(6)?,
            deleted: row.get::<_, i64>(7)? != 0,
        },
        "expired" => OpState::Expired,
        "refused" => OpState::Refused(row.get::<_, Option<String>>(8)?.unwrap_or_default()),
        _ => OpState::Pending,
    };
    Ok(Op {
        op_id: row.get(0)?,
        note_id: row.get(1)?,
        kind: OpKind::parse(&row.get::<_, String>(2)?),
        base_revision: row.get(3)?,
        draft: draft.and_then(|draft| serde_json::from_str(&draft).ok()),
        state,
        created_at: u64::try_from(row.get::<_, i64>(9)?).unwrap_or_default(),
        attempts: row.get(10)?,
        memory_generation: row.get(11)?,
    })
}

/// Queue `op` under the project memory generation this computer knows.
fn insert(tx: &Transaction<'_>, mut op: Op) -> io::Result<Op> {
    op.memory_generation = memory_generation(tx)?;
    tx.execute(
        "insert into outbox (op_id, seq, note_id, kind, created_at) \
         values (?1, (select coalesce(max(seq), 0) + 1 from outbox), ?2, ?3, ?4)",
        params![
            op.op_id,
            op.note_id,
            op.kind.as_str(),
            i64::try_from(op.created_at).unwrap_or(i64::MAX)
        ],
    )
    .map_err(sql)?;
    update(tx, &op)?;
    Ok(op)
}

fn memory_generation(tx: &Connection) -> io::Result<Option<i64>> {
    let value: Option<String> = tx
        .query_row("select value from meta where key = 'memory_generation'", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(sql)?;
    Ok(value.and_then(|value| value.parse().ok()))
}

fn update(tx: &Transaction<'_>, op: &Op) -> io::Result<()> {
    let (state, revision, deleted, refused) = match &op.state {
        OpState::Pending => ("pending", None, false, None),
        OpState::Conflict { revision, deleted } => ("conflict", *revision, *deleted, None),
        OpState::Expired => ("expired", None, false, None),
        OpState::Refused(code) => ("refused", None, false, Some(code.as_str())),
    };
    let draft = op.draft.as_ref().map(serde_json::to_string).transpose().map_err(json)?;
    tx.execute(
        "update outbox set note_id = ?2, kind = ?3, base_revision = ?4, draft = ?5, state = ?6, \
         conflict_revision = ?7, conflict_deleted = ?8, refused = ?9, created_at = ?10, attempts = ?11, \
         memory_generation = ?12 where op_id = ?1",
        params![
            op.op_id,
            op.note_id,
            op.kind.as_str(),
            op.base_revision,
            draft,
            state,
            revision,
            deleted,
            refused,
            i64::try_from(op.created_at).unwrap_or(i64::MAX),
            op.attempts,
            op.memory_generation
        ],
    )
    .map_err(sql)?;
    Ok(())
}

fn remove(tx: &Transaction<'_>, op_id: &str) -> io::Result<()> {
    tx.execute("delete from outbox where op_id = ?1", [op_id])
        .map_err(sql)?;
    Ok(())
}
