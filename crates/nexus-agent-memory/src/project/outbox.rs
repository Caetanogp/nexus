//! The outbox: edits made here, kept until Gateway answers them.
//!
//! Each edit is an operation with its own ID (its `Idempotency-Key`) and, for an edit or delete, the revision it was
//! based on (its `If-Match`). Operations on one note go out one at a time, in order. An edit made while an earlier one
//! is unsent joins it only when it was made on top of it; one made while an earlier one is out waits for its answer
//! and takes the revision it made. The request is frozen when it is first sent, so a retry sends the same bytes under
//! the same ID, and a lost answer is replayed by Gateway, never applied twice.

use std::collections::HashSet;
use std::io;

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::cache::{Access, access, advance, bury, current, forget_notes, held, meta, store_note};
use super::{ProjectCache, ProjectNote, Tombstone, json, sql};

/// An operation is never sent once it is this old: Gateway keeps its receipt for 30 days, so a retry after that
/// could be applied twice. It waits for the person instead, and a fresh action makes a new operation.
pub const SEND_WINDOW_SECS: u64 = 29 * 24 * 60 * 60;

/// The refusal code of an operation made for an older project memory generation, the same as Gateway's.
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

/// What an editor showed when it opened: the note's revision, the project memory generation, and the queued
/// operation it showed on top, if any. A save carries it, so it never lands on a version its editor did not show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub revision: i64,
    pub memory_generation: Option<i64>,
    pub based_on_op: Option<String>,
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
    /// Refused for another reason, by Gateway's code (no write access, a purge, an invalid note). The draft waits.
    Refused(String),
}

/// What [`ProjectCache::keep_mine`] did with a draft from review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// Queued again, as this operation.
    Queued(Box<Op>),
    /// Nothing to send: the operation was answered already, or it deleted a note that is gone.
    Gone,
    /// A delete made before the project's notes were purged: there is nothing left to delete, so it left review. Tell
    /// the person.
    Purged,
    /// The draft's note is gone, or was purged since: it stays in review, and [`ProjectCache::save_as_new`] saves it
    /// as a new note.
    NoteGone,
}

/// The request an operation sends, fixed when it is first sent: every retry sends exactly this.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    /// The JSON body, byte for byte. None for a delete.
    pub body: Option<String>,
    /// The `If-Match` revision of an edit or delete.
    pub if_match: Option<i64>,
    /// `Nexus-Memory-Generation`.
    pub memory_generation: i64,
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
    /// The project memory generation it was made under. None before the first sync told this computer one.
    pub memory_generation: Option<i64>,
    /// Its ID comes from a stable source (an import, a relayed write): no other edit ever joins it.
    pub stable: bool,
    /// Set when it is first sent.
    pub request: Option<Request>,
}

/// Gateway's answer to an operation, as the app reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A create or edit committed at `revision`. A replayed answer carries no note: the feed brings it.
    Saved {
        revision: i64,
        note: Option<Box<ProjectNote>>,
    },
    /// A delete committed.
    Deleted { revision: i64 },
    /// A create's ID is taken (`note_exists`): an earlier send of it committed, or the note was deleted since.
    Exists { revision: i64, deleted: bool },
    /// The base revision is stale (`version_mismatch`) or the note is gone (`note_deleted`, or `note_not_found` on
    /// the read after a 412).
    Conflict { revision: Option<i64>, deleted: bool },
    /// Another refusal, by code.
    Refused(String),
}

impl ProjectCache {
    /// Queue a new note. Returns the operation; its `note_id` is the note's ID.
    pub fn create(&mut self, draft: Draft) -> io::Result<Op> {
        let note = Uuid::new_v4().to_string();
        let op = Uuid::new_v4().to_string();
        self.queue_create(&note, &op, draft, false)?
            .ok_or_else(|| io::Error::other("A new note ID was already taken."))
    }

    /// Queue a note with IDs the caller derived from a stable source, so a retried copy or a second delivery makes no
    /// second note. None: that operation was queued or answered already, or the note is already here.
    pub fn create_with_ids(&mut self, note_id: &str, op_id: &str, draft: Draft) -> io::Result<Option<Op>> {
        self.queue_create(note_id, op_id, draft, true)
    }

    fn queue_create(&mut self, note_id: &str, op_id: &str, draft: Draft, stable: bool) -> io::Result<Option<Op>> {
        let now = (self.clock)();
        let tx = self.write()?;
        writable(&tx)?;
        let queued: bool = tx
            .query_row(
                "select exists (select 1 from outbox where note_id = ?1)",
                [note_id],
                |row| row.get(0),
            )
            .map_err(sql)?;
        if queued || known(&tx, op_id)? || held(&tx, note_id)?.is_some() {
            return Ok(None);
        }
        let mut op = new_op(note_id, OpKind::Create, None, Some(draft), now);
        op.op_id = op_id.to_owned();
        op.stable = stable;
        let op = insert(&tx, op, None)?;
        tx.commit().map_err(sql)?;
        Ok(Some(op))
    }

    /// Queue an edit of a note as shown now (a tool call that reads and writes in one step). An edit not yet sent
    /// takes the new draft instead.
    pub fn edit(&mut self, note_id: &str, draft: Draft) -> io::Result<Op> {
        self.change(note_id, OpKind::Edit, Some(draft), None, None)?
            .ok_or_else(not_found)
    }

    /// Queue an edit under an operation ID the caller derived from a stable source, so a second delivery of it queues
    /// nothing. None: it was queued or answered already.
    pub fn edit_as(&mut self, note_id: &str, op_id: &str, draft: Draft) -> io::Result<Option<Op>> {
        self.change(note_id, OpKind::Edit, Some(draft), Some(op_id), None)
    }

    /// Queue a delete of a note as shown now; the note hides at once. None: the note was only queued here, so the
    /// delete cancelled it and nothing goes to Gateway.
    pub fn delete(&mut self, note_id: &str) -> io::Result<Option<Op>> {
        self.change(note_id, OpKind::Delete, None, None, None)
    }

    /// [`ProjectCache::delete`] under a stable operation ID, as [`ProjectCache::edit_as`].
    pub fn delete_as(&mut self, note_id: &str, op_id: &str) -> io::Result<Option<Op>> {
        self.change(note_id, OpKind::Delete, None, Some(op_id), None)
    }

    /// Save an editor that showed `seen`. It is sent on the revision the editor showed, so if the note moved on, or
    /// the project's notes were purged, since it opened, the draft waits for review and never overwrites anything.
    pub fn edit_seen(&mut self, note_id: &str, seen: &Seen, draft: Draft) -> io::Result<Op> {
        self.change(note_id, OpKind::Edit, Some(draft), None, Some(seen))?
            .ok_or_else(not_found)
    }

    /// A delete on what `seen` showed, as [`ProjectCache::edit_seen`] (an agent's forget on what it recalled).
    pub fn delete_seen(&mut self, note_id: &str, seen: &Seen) -> io::Result<Option<Op>> {
        self.change(note_id, OpKind::Delete, None, None, Some(seen))
    }

    /// A delete the person confirmed on what `seen` showed (the Memory page), as [`ProjectCache::delete_seen`].
    /// Refused ([`IN_REVIEW`]) while an edit of the live note waits for review: the person settles that first, so a
    /// confirm the page showed before it never deletes a newer edit. Checked in the same write as the delete.
    pub fn delete_confirmed(&mut self, note_id: &str, seen: &Seen) -> io::Result<Option<Op>> {
        self.change_guarded(note_id, OpKind::Delete, None, None, Some(seen), true)
    }

    fn change(
        &mut self,
        note_id: &str,
        kind: OpKind,
        draft: Option<Draft>,
        fixed: Option<&str>,
        seen: Option<&Seen>,
    ) -> io::Result<Option<Op>> {
        self.change_guarded(note_id, kind, draft, fixed, seen, false)
    }

    fn change_guarded(
        &mut self,
        note_id: &str,
        kind: OpKind,
        draft: Option<Draft>,
        fixed: Option<&str>,
        seen: Option<&Seen>,
        wait_for_review: bool,
    ) -> io::Result<Option<Op>> {
        let now = (self.clock)();
        let tx = self.write()?;
        writable(&tx)?;
        // A note gone since is handled below; a live one keeps an edit in review until the person settles it.
        if wait_for_review && live_revision(&tx, note_id)?.is_some() && edit_in_review(&tx, note_id)? {
            return Err(io::Error::other(IN_REVIEW));
        }
        if let Some(op_id) = fixed
            && known(&tx, op_id)?
        {
            return Ok(None);
        }
        let waiting = last_pending(&tx, note_id)?;
        let pending_create = waiting.as_ref().is_some_and(|op| op.kind == OpKind::Create);
        let fresh = |base| with_id(new_op(note_id, kind, base, draft.clone(), now), fixed);
        let memory_generation = memory_generation(&tx)?;
        let older = |seen: &Seen| seen.memory_generation != memory_generation;
        // A draft the person's editor showed waits for review, under the generation the editor showed, so keeping it
        // later never lands on a note that took its ID after a purge.
        let hold = |op: Op, state: OpState, seen: &Seen| hold_for_review(&tx, op, state, seen.memory_generation);
        if (live_revision(&tx, note_id)?.is_none() && !pending_create) || held_deleted(&tx, note_id)? {
            // An editor that showed the note, or a draft of it, keeps its text when the note was deleted, purged or
            // cancelled since it opened.
            let Some(seen) =
                seen.filter(|seen| kind == OpKind::Edit && (seen.revision > 0 || seen.based_on_op.is_some()))
            else {
                return Err(not_found());
            };
            let state = if older(seen) {
                OpState::Refused(GENERATION_CHANGED.into())
            } else {
                OpState::Conflict {
                    revision: tombstone_revision(&tx, note_id)?,
                    deleted: true,
                }
            };
            let op = hold(fresh(Some(seen.revision)), state, seen)?;
            tx.commit().map_err(sql)?;
            return Ok(Some(op));
        }
        let op = match (waiting, seen) {
            // A delete is queued: it stands. An editor that showed the note keeps its text for review.
            (Some(op), seen) if op.kind == OpKind::Delete => match (kind, seen) {
                (OpKind::Edit, Some(seen)) => {
                    let state = OpState::Conflict {
                        revision: live_revision(&tx, note_id)?,
                        deleted: false,
                    };
                    Some(hold(fresh(Some(seen.revision)), state, seen)?)
                }
                (OpKind::Edit, None) => return Err(not_found()),
                _ => Some(op),
            },
            // The project's notes were purged since the editor opened: its ID and revision may name another note now.
            (_, Some(seen)) if older(seen) => Some(hold(
                fresh(Some(seen.revision)),
                OpState::Refused(GENERATION_CHANGED.into()),
                seen,
            )?),
            // The editor showed another version than the one queued now (Gateway's, an earlier draft, or a draft
            // dropped or answered since): what is queued or saved stands, this one waits.
            (waiting, Some(seen))
                if seen.based_on_op.as_deref() != waiting.as_ref().map(|last| last.op_id.as_str()) =>
            {
                let state = OpState::Conflict {
                    revision: live_revision(&tx, note_id)?,
                    deleted: false,
                };
                Some(hold(fresh(Some(seen.revision)), state, seen)?)
            }
            // The editor showed the queued edit and nothing went out yet: it takes the new draft. A stable operation
            // never joins another or takes another in, so its ID stays the one Gateway sees.
            (Some(last), _) if last.attempts == 0 && !last.stable && fixed.is_none() => {
                join(&tx, last, kind, draft.clone())?
            }
            (Some(last), _) => Some(insert(&tx, fresh(None), Some(&last.op_id))?),
            (None, seen) => {
                let base = match seen {
                    Some(seen) => Some(seen.revision),
                    None => live_revision(&tx, note_id)?,
                };
                Some(insert(&tx, fresh(base), None)?)
            }
        };
        tx.commit().map_err(sql)?;
        Ok(op)
    }

    /// The operations to send now, each counted as an attempt: per note, its first waiting operation, when it knows
    /// its base revision and its memory generation. Nothing is sent without write access, or while a snapshot is due
    /// or staged. One older than [`SEND_WINDOW_SECS`] moves to review instead. The first claim fixes its request.
    pub fn claim_next(&mut self) -> io::Result<Vec<Op>> {
        let now = (self.clock)();
        let tx = self.write()?;
        if access(&tx)? != Access::Write || meta(&tx, "cursor")?.is_none() {
            return Ok(Vec::new());
        }
        let mut seen = HashSet::new();
        let mut claimed = Vec::new();
        for mut op in all(&tx)? {
            if op.state != OpState::Pending || !seen.insert(op.note_id.clone()) {
                continue;
            }
            if now.saturating_sub(op.created_at) > SEND_WINDOW_SECS {
                op.state = OpState::Expired;
                update(&tx, &op)?;
                followers_to_review(&tx, &op, live_revision(&tx, &op.note_id)?)?;
                continue;
            }
            // Every queued operation names its generation ([`writable`]).
            let Some(memory_generation) = op.memory_generation else {
                continue;
            };
            if op.kind != OpKind::Create && op.base_revision.is_none() {
                continue;
            }
            if op.request.is_none() {
                op.request = Some(request(&op, memory_generation)?);
            }
            op.attempts += 1;
            update(&tx, &op)?;
            claimed.push(op);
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
                rebase_next(&tx, op_id, revision)?;
            }
            Outcome::Deleted { revision } => gone(&tx, &op, Some(revision))?,
            Outcome::Conflict {
                revision,
                deleted: true,
            } if op.kind == OpKind::Delete => {
                // Deleted already: the delete stands.
                gone(&tx, &op, revision)?;
            }
            Outcome::Conflict {
                revision,
                deleted: true,
            } => {
                // The note is gone: it leaves the cache, and the draft waits for the person.
                forget(&tx, &note_id, revision)?;
                op.state = OpState::Conflict {
                    revision,
                    deleted: true,
                };
                update(&tx, &op)?;
                to_review_after_delete(&tx, &note_id)?;
            }
            Outcome::Exists {
                revision,
                deleted: true,
            } => {
                // An earlier send committed and the note was deleted since: the person's draft waits for review.
                forget(&tx, &note_id, Some(revision))?;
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
                // An earlier send committed, and the note may have moved on since: the feed brings it, and edits
                // written on top of this draft wait for the person rather than land on a version they never saw.
                remove(&tx, op_id)?;
                followers_to_review(&tx, &op, Some(revision))?;
            }
            Outcome::Conflict { revision, deleted } => {
                op.state = OpState::Conflict { revision, deleted };
                update(&tx, &op)?;
                followers_to_review(&tx, &op, revision)?;
            }
            Outcome::Refused(code) => {
                op.state = OpState::Refused(code);
                update(&tx, &op)?;
                followers_to_review(&tx, &op, live_revision(&tx, &note_id)?)?;
            }
        }
        prune_settled(&tx, now)?;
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

    /// The person keeps their draft over the note as review showed it: a fresh action, so it goes as a new operation
    /// under the current memory generation. `shown` is the revision of Gateway's version review showed next to the
    /// draft, required for an edit or delete of a note that is here: the change is based on it, so one made since
    /// still conflicts. A create never sent is sent again as it is. A draft whose note is gone, or that was made
    /// before a purge, is [`Kept::NoteGone`]: [`ProjectCache::save_as_new`] saves it. A delete of a note that is gone
    /// is done; one made before a purge has nothing left to delete and leaves review ([`Kept::Purged`]).
    pub fn keep_mine(&mut self, op_id: &str, shown: Option<i64>) -> io::Result<Kept> {
        let now = (self.clock)();
        let tx = self.write()?;
        writable(&tx)?;
        let Some(mut op) = one(&tx, op_id)? else {
            return Ok(Kept::Gone);
        };
        let current = memory_generation(&tx)?;
        let purged_since = op.memory_generation != current;
        let live = if purged_since {
            None
        } else {
            live_revision(&tx, &op.note_id)?
        };
        let never_made = op.kind == OpKind::Create && !held_deleted(&tx, &op.note_id)?;
        match (op.kind, live) {
            (OpKind::Delete, None) => {
                remove(&tx, op_id)?;
                tx.commit().map_err(sql)?;
                return Ok(if purged_since { Kept::Purged } else { Kept::Gone });
            }
            (OpKind::Create, None) if !purged_since && never_made => op.base_revision = None,
            (_, None) => return Ok(Kept::NoteGone),
            (kind, Some(_)) => {
                op.base_revision = Some(shown.ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Keeping a draft needs the revision review showed.",
                    )
                })?);
                if kind == OpKind::Create {
                    op.kind = OpKind::Edit;
                }
            }
        }
        // A new operation in the old one's place, so operations queued after it still wait for it.
        requeue(&tx, &mut op, now, current)?;
        tx.commit().map_err(sql)?;
        Ok(Kept::Queued(Box::new(op)))
    }

    /// Save a draft from review as a new note, with a new note ID that nothing else can have taken. Edits that
    /// waited for it go to review. A delete has no draft to save.
    pub fn save_as_new(&mut self, op_id: &str) -> io::Result<Option<Op>> {
        let now = (self.clock)();
        let tx = self.write()?;
        writable(&tx)?;
        let Some(mut op) = one(&tx, op_id)? else {
            return Ok(None);
        };
        if op.draft.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "A delete has no draft to save as a new note.",
            ));
        }
        followers_to_review(&tx, &op, live_revision(&tx, &op.note_id)?)?;
        op.kind = OpKind::Create;
        op.note_id = Uuid::new_v4().to_string();
        op.base_revision = None;
        let current = memory_generation(&tx)?;
        requeue(&tx, &mut op, now, current)?;
        tx.commit().map_err(sql)?;
        Ok(Some(op))
    }

    /// The person drops their draft. Edits queued on top of it wait for review; with a create gone, they go too.
    /// Refused while the person can't read the project (no access, or its memory is off): a page drawn before then
    /// can't drop a draft it should no longer show.
    pub fn discard(&mut self, op_id: &str) -> io::Result<()> {
        let tx = self.write()?;
        if access(&tx)? == Access::None {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, NO_READ));
        }
        let Some(op) = one(&tx, op_id)? else {
            return Ok(());
        };
        remove(&tx, op_id)?;
        if op.kind == OpKind::Create && held(&tx, &op.note_id)?.is_none() {
            tx.execute("delete from outbox where note_id = ?1", [&op.note_id])
                .map_err(sql)?;
        } else if let Some(revision) = live_revision(&tx, &op.note_id)? {
            followers_to_review(&tx, &op, Some(revision))?;
        } else {
            to_review_after_delete(&tx, &op.note_id)?;
        }
        tx.commit().map_err(sql)
    }

    /// Gateway answered with project memory generation `generation` (snapshot, changes, the memory state). A higher
    /// one than this computer knew means the project's notes were purged: IDs and revisions start over, so the cached
    /// notes and cursor are dropped (the next read is a snapshot), and operations made for an older generation are
    /// void. They are never sent; their drafts wait for the person. Returns how many it voided.
    pub fn observe_memory_generation(&mut self, generation: i64) -> io::Result<usize> {
        let tx = self.write()?;
        let known = memory_generation(&tx)?;
        if known.is_some_and(|known| known >= generation) {
            return Ok(0);
        }
        if known.is_some() {
            forget_notes(&tx)?;
            tx.execute("delete from meta where key = 'cursor'", []).map_err(sql)?;
            advance(&tx)?;
        }
        // No write is queued before a generation is known ([`writable`]), so none is ever adopted into one.
        let voided = tx
            .execute(
                "update outbox set state = 'refused', refused = ?2 \
                 where state = 'pending' and (memory_generation is null or memory_generation < ?1)",
                params![generation, GENERATION_CHANGED],
            )
            .map_err(sql)?;
        tx.execute(
            "insert or replace into meta (key, value) values ('memory_generation', ?1)",
            [generation.to_string()],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
        Ok(voided)
    }
}

/// Queue nothing without write access: a session that was running when access changed follows it at once. Nor
/// before the first sync told this computer the project memory generation: an operation must name the generation it
/// was made for, so a purge it never saw can't adopt it.
fn writable(tx: &Connection) -> io::Result<()> {
    if access(tx)? != Access::Write {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "You can't change this project's memory.",
        ));
    }
    if memory_generation(tx)?.is_none() {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, NOT_SYNCED));
    }
    Ok(())
}

/// The error of a change to a project's drafts the person can't read now.
const NO_READ: &str = "You can't reach this project's memory now, so its drafts stay as they are.";

/// The error of a write made before the project's memory first synced.
pub const NOT_SYNCED: &str = "This project's memory has not synced yet. Try again in a moment.";

/// Fold a new edit or delete into an operation not yet sent. None: a delete cancelled a create never sent. The
/// operation takes a new ID, safe since nothing was sent under the old one, so an editor that showed the earlier
/// draft can tell it was replaced.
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
    op.op_id = rename(tx, &op.op_id)?;
    update(tx, &op)?;
    Ok(Some(op))
}

/// Give an operation a new ID, and the operations waiting for it the same new predecessor.
fn rename(tx: &Connection, op_id: &str) -> io::Result<String> {
    let fresh = Uuid::new_v4().to_string();
    tx.execute("update outbox set op_id = ?2 where op_id = ?1", [op_id, fresh.as_str()])
        .map_err(sql)?;
    tx.execute(
        "update outbox set after_op = ?2 where after_op = ?1",
        [op_id, fresh.as_str()],
    )
    .map_err(sql)?;
    Ok(fresh)
}

fn with_id(mut op: Op, fixed: Option<&str>) -> Op {
    if let Some(op_id) = fixed {
        op.op_id = op_id.to_owned();
        op.stable = true;
    }
    op
}

/// The request an operation sends, as Gateway's contract shapes it.
fn request(op: &Op, memory_generation: i64) -> io::Result<Request> {
    let draft = op.draft.clone().unwrap_or_default();
    let body = match op.kind {
        OpKind::Create => {
            let mut body = serde_json::json!({ "id": op.note_id, "title": draft.title, "body": draft.body });
            if !draft.tags.is_empty() {
                body["tags"] = serde_json::json!(draft.tags);
            }
            if let Some(source) = draft.import_source {
                body["importSource"] = serde_json::json!(source);
            }
            Some(body)
        }
        OpKind::Edit => Some(serde_json::json!({ "title": draft.title, "body": draft.body, "tags": draft.tags })),
        OpKind::Delete => None,
    };
    Ok(Request {
        body: body
            .map(|body| serde_json::to_string(&body))
            .transpose()
            .map_err(json)?,
        if_match: op.base_revision,
        memory_generation,
    })
}

/// Whether an operation ID is queued, or left the outbox within the offline window (the `outbox_exit` trigger).
fn known(tx: &Connection, op_id: &str) -> io::Result<bool> {
    tx.query_row(
        "select exists (select 1 from outbox where op_id = ?1) or exists (select 1 from settled where op_id = ?1)",
        [op_id],
        |row| row.get(0),
    )
    .map_err(sql)
}

/// Forget operation IDs older than Gateway's receipts.
fn prune_settled(tx: &Connection, now: u64) -> io::Result<()> {
    let now = i64::try_from(now).unwrap_or(i64::MAX);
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
        stable: false,
        request: None,
    }
}

/// The note's revision when it is live here.
fn live_revision(tx: &Connection, note_id: &str) -> io::Result<Option<i64>> {
    tx.query_row("select revision from notes where id = ?1", [note_id], |row| row.get(0))
        .optional()
        .map_err(sql)
}

fn held_deleted(tx: &Connection, note_id: &str) -> io::Result<bool> {
    tx.query_row(
        "select exists (select 1 from tombstones where id = ?1)",
        [note_id],
        |row| row.get(0),
    )
    .map_err(sql)
}

/// The note is gone: it leaves the cached notes, with a tombstone when its final revision is known.
fn forget(tx: &Connection, note_id: &str, revision: Option<i64>) -> io::Result<()> {
    match revision {
        Some(revision) => bury(
            tx,
            &Tombstone {
                id: note_id.to_owned(),
                revision,
            },
        ),
        None => {
            tx.execute("delete from notes where id = ?1", [note_id]).map_err(sql)?;
            Ok(())
        }
    }
}

/// The note is deleted: drop the operation, keep the tombstone, and send what came after it to review.
fn gone(tx: &Transaction<'_>, op: &Op, revision: Option<i64>) -> io::Result<()> {
    remove(tx, &op.op_id)?;
    forget(tx, &op.note_id, revision)?;
    to_review_after_delete(tx, &op.note_id)
}

fn tombstone_revision(tx: &Connection, note_id: &str) -> io::Result<Option<i64>> {
    tx.query_row("select revision from tombstones where id = ?1", [note_id], |row| {
        row.get(0)
    })
    .optional()
    .map_err(sql)
}

/// The operation that waited for this one's answer takes the revision it made. Only that one: each after it waits
/// for its own predecessor, whatever waits for review between them.
fn rebase_next(tx: &Connection, op_id: &str, revision: i64) -> io::Result<()> {
    tx.execute(
        "update outbox set base_revision = ?2, after_op = null \
         where after_op = ?1 and base_revision is null and kind != 'create' and state = 'pending'",
        params![op_id, revision],
    )
    .map_err(sql)?;
    Ok(())
}

/// Operations written on top of `op`, and on top of those, can't go out without it: they wait for the person too.
/// Others on the note are not theirs to hold.
fn followers_to_review(tx: &Connection, op: &Op, revision: Option<i64>) -> io::Result<()> {
    tx.execute(
        "with recursive chain (op_id) as ( \
             select op_id from outbox where after_op = ?1 \
             union select outbox.op_id from outbox join chain on outbox.after_op = chain.op_id) \
         update outbox set state = 'conflict', conflict_revision = ?2, conflict_deleted = 0, after_op = null \
         where op_id in (select op_id from chain) and state = 'pending' and base_revision is null",
        params![op.op_id, revision],
    )
    .map_err(sql)?;
    Ok(())
}

/// Why a delete confirmed on the page was refused: an edit of the note waits for review.
pub const IN_REVIEW: &str = "An edit of this note waits for you. Settle it first, then delete the note.";

/// Whether an edit of `note_id` waits for review. A delete held for review doesn't count: a later delete on the
/// version shown supersedes it.
fn edit_in_review(tx: &Connection, note_id: &str) -> io::Result<bool> {
    tx.query_row(
        "select exists(select 1 from outbox where note_id = ?1 and kind = 'edit' and state != 'pending')",
        [note_id],
        |row| row.get(0),
    )
    .map_err(sql)
}

/// The note is gone: waiting edits can't apply (an edit never brings a note back), so they go to review; waiting
/// deletes are done.
pub(super) fn to_review_after_delete(tx: &Connection, note_id: &str) -> io::Result<()> {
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

/// The newest operation on a note that waits to be sent. One waiting for review never takes a later edit in.
fn last_pending(tx: &Connection, note_id: &str) -> io::Result<Option<Op>> {
    tx.query_row(
        &format!("select {COLUMNS} from outbox where note_id = ?1 and state = 'pending' order by seq desc limit 1"),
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
     refused, created_at, attempts, memory_generation, stable, request";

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
    let request: Option<String> = row.get(13)?;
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
        stable: row.get(12)?,
        request: request.and_then(|request| serde_json::from_str(&request).ok()),
    })
}

/// Queue `op` under the project memory generation this computer knows. `after` is the operation it waits for, whose
/// answer gives it its base revision.
fn insert(tx: &Transaction<'_>, mut op: Op, after: Option<&str>) -> io::Result<Op> {
    op.memory_generation = memory_generation(tx)?;
    tx.execute(
        "insert into outbox (op_id, seq, note_id, kind, created_at, after_op) \
         values (?1, (select coalesce(max(seq), 0) + 1 from outbox), ?2, ?3, ?4, ?5)",
        params![
            op.op_id,
            op.note_id,
            op.kind.as_str(),
            i64::try_from(op.created_at).unwrap_or(i64::MAX),
            after
        ],
    )
    .map_err(sql)?;
    update(tx, &op)?;
    Ok(op)
}

/// Send `op` again as a fresh action: a new ID, from now, under the current generation, waiting for nothing.
fn requeue(tx: &Transaction<'_>, op: &mut Op, now: u64, generation: Option<i64>) -> io::Result<()> {
    op.op_id = rename(tx, &op.op_id)?;
    op.state = OpState::Pending;
    op.attempts = 0;
    op.created_at = now;
    op.stable = false;
    op.request = None;
    op.memory_generation = generation;
    update(tx, op)?;
    tx.execute("update outbox set after_op = null where op_id = ?1", [&op.op_id])
        .map_err(sql)?;
    Ok(())
}

/// Queue `op` for review in `state`, under the memory generation its editor showed.
fn hold_for_review(tx: &Transaction<'_>, op: Op, state: OpState, generation: Option<i64>) -> io::Result<Op> {
    let mut op = insert(tx, op, None)?;
    op.state = state;
    op.memory_generation = generation;
    update(tx, &op)?;
    Ok(op)
}

fn memory_generation(tx: &Connection) -> io::Result<Option<i64>> {
    Ok(meta(tx, "memory_generation")?.and_then(|value| value.parse().ok()))
}

fn update(tx: &Connection, op: &Op) -> io::Result<()> {
    let (state, revision, deleted, refused) = match &op.state {
        OpState::Pending => ("pending", None, false, None),
        OpState::Conflict { revision, deleted } => ("conflict", *revision, *deleted, None),
        OpState::Expired => ("expired", None, false, None),
        OpState::Refused(code) => ("refused", None, false, Some(code.as_str())),
    };
    let draft = op.draft.as_ref().map(serde_json::to_string).transpose().map_err(json)?;
    let request = op
        .request
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(json)?;
    tx.execute(
        "update outbox set note_id = ?2, kind = ?3, base_revision = ?4, draft = ?5, state = ?6, \
         conflict_revision = ?7, conflict_deleted = ?8, refused = ?9, created_at = ?10, attempts = ?11, \
         memory_generation = ?12, stable = ?13, request = ?14 where op_id = ?1",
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
            op.memory_generation,
            op.stable,
            request
        ],
    )
    .map_err(sql)?;
    Ok(())
}

fn remove(tx: &Connection, op_id: &str) -> io::Result<()> {
    tx.execute("delete from outbox where op_id = ?1", [op_id])
        .map_err(sql)?;
    Ok(())
}
