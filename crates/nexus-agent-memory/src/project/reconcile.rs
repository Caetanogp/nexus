//! Matching the outbox to a fresh snapshot, in the transaction that swaps it in.
//!
//! A snapshot follows a first sync, or a reset when this computer was away longer than Gateway keeps its feed. Each
//! waiting operation is checked against the notes the snapshot holds:
//! - a create whose note is there already committed: it leaves the outbox, and edits written on top of its draft wait
//!   for the person, since the note may have moved on;
//! - a create whose note was deleted, or an edit of a note that is gone, waits for the person (an edit never brings a
//!   note back), and a delete of a note that is gone is done;
//! - an operation older than the send window waits for the person: a fresh action sends it as a new operation;
//! - the rest are sent as they are, with their revision, and Gateway's `If-Match` check decides.

use std::collections::HashSet;
use std::io;

use rusqlite::{Connection, OptionalExtension, params};

use super::outbox::{self, OpKind, OpState, SEND_WINDOW_SECS, to_review_after_delete};
use super::sql;

/// What a snapshot did to the outbox, for the person and the logs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reconciled {
    /// Operations that had already committed, or deletes of notes that are gone.
    pub done: usize,
    /// Operations that now wait for the person.
    pub to_review: usize,
    /// Operations still to send.
    pub to_send: usize,
}

pub(super) fn after_snapshot(tx: &Connection, now: u64) -> io::Result<Reconciled> {
    let mut result = Reconciled::default();
    let mut seen = HashSet::new();
    for op in outbox::all(tx)? {
        // An earlier step may have moved it.
        let state: Option<String> = tx
            .query_row("select state from outbox where op_id = ?1", [&op.op_id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(sql)?;
        if op.state != OpState::Pending || state.as_deref() != Some("pending") {
            continue;
        }
        let first = seen.insert(op.note_id.clone());
        let live: Option<i64> = revision(tx, "notes", &op.note_id)?;
        let deleted: Option<i64> = revision(tx, "tombstones", &op.note_id)?;
        match op.kind {
            OpKind::Create if live.is_some() => {
                tx.execute("delete from outbox where op_id = ?1", [&op.op_id])
                    .map_err(sql)?;
                result.to_review += tx
                    .execute(
                        "update outbox set state = 'conflict', conflict_revision = ?2, conflict_deleted = 0 \
                         where note_id = ?1 and state = 'pending' and base_revision is null and kind != 'create'",
                        params![op.note_id, live],
                    )
                    .map_err(sql)?;
                result.done += 1;
                continue;
            }
            OpKind::Create if deleted.is_some() => {
                review(tx, &op.op_id, "conflict", deleted, true)?;
                to_review_after_delete(tx, &op.note_id)?;
                result.to_review += 1;
                continue;
            }
            OpKind::Edit if live.is_none() && op.base_revision.is_some() => {
                review(tx, &op.op_id, "conflict", deleted, true)?;
                result.to_review += 1;
                continue;
            }
            OpKind::Delete if live.is_none() && op.base_revision.is_some() => {
                tx.execute("delete from outbox where op_id = ?1", [&op.op_id])
                    .map_err(sql)?;
                result.done += 1;
                continue;
            }
            _ => {}
        }
        if first && now.saturating_sub(op.created_at) > SEND_WINDOW_SECS {
            review(tx, &op.op_id, "expired", None, false)?;
            result.to_review += 1;
        } else {
            result.to_send += 1;
        }
    }
    Ok(result)
}

fn revision(tx: &Connection, table: &str, id: &str) -> io::Result<Option<i64>> {
    tx.query_row(&format!("select revision from {table} where id = ?1"), [id], |row| {
        row.get(0)
    })
    .optional()
    .map_err(sql)
}

fn review(tx: &Connection, op_id: &str, state: &str, revision: Option<i64>, deleted: bool) -> io::Result<()> {
    tx.execute(
        "update outbox set state = ?2, conflict_revision = ?3, conflict_deleted = ?4 where op_id = ?1",
        params![op_id, state, revision, deleted],
    )
    .map_err(sql)?;
    Ok(())
}
