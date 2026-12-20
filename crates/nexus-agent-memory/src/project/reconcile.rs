//! Matching the outbox to a fresh snapshot, in the snapshot's transaction.
//!
//! A snapshot follows a first sync, or a reset when this computer was away longer than Gateway keeps its feed. Each
//! waiting operation is checked against the notes the snapshot holds:
//! - a create whose note is there already committed: it leaves the outbox;
//! - a create whose note was deleted, or an edit of a note that is gone, waits for the person (an edit never brings a
//!   note back), and a delete of a note that is gone is done;
//! - an operation older than the send window waits for the person: a fresh action sends it as a new operation;
//! - the rest are sent as they are, with their revision, and Gateway's `If-Match` check decides.

use std::io;

use rusqlite::{OptionalExtension, Transaction};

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

pub(super) fn after_snapshot(tx: &Transaction<'_>, now: u64) -> io::Result<Reconciled> {
    let mut result = Reconciled::default();
    let mut seen = std::collections::HashSet::new();
    for op in outbox::all(tx)? {
        if op.state != OpState::Pending {
            continue;
        }
        let first = seen.insert(op.note_id.clone());
        let live: Option<i64> = tx
            .query_row("select revision from notes where id = ?1", [&op.note_id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(sql)?;
        let deleted: Option<i64> = tx
            .query_row("select revision from tombstones where id = ?1", [&op.note_id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(sql)?;
        match op.kind {
            OpKind::Create if live.is_some() => {
                tx.execute("delete from outbox where op_id = ?1", [&op.op_id])
                    .map_err(sql)?;
                if let Some(revision) = live {
                    tx.execute(
                        "update outbox set base_revision = ?2 \
                         where note_id = ?1 and base_revision is null and kind != 'create'",
                        rusqlite::params![op.note_id, revision],
                    )
                    .map_err(sql)?;
                }
                result.done += 1;
                continue;
            }
            OpKind::Create if deleted.is_some() => {
                review(tx, &op.op_id, "conflict", deleted)?;
                to_review_after_delete(tx, &op.note_id)?;
                result.to_review += 1;
                continue;
            }
            OpKind::Edit if live.is_none() && op.base_revision.is_some() => {
                review(tx, &op.op_id, "conflict", deleted)?;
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
            review(tx, &op.op_id, "expired", None)?;
            result.to_review += 1;
        } else {
            result.to_send += 1;
        }
    }
    Ok(result)
}

fn review(tx: &Transaction<'_>, op_id: &str, state: &str, revision: Option<i64>) -> io::Result<()> {
    let deleted = state == "conflict";
    tx.execute(
        "update outbox set state = ?2, conflict_revision = ?3, conflict_deleted = ?4 where op_id = ?1",
        rusqlite::params![op_id, state, revision, deleted],
    )
    .map_err(sql)?;
    Ok(())
}
