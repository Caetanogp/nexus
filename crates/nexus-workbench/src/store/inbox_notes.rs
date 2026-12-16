//! The `inbox` table's rows that are not messages: a child's results on their way to its parent (`result`), and a
//! subscribed session's result waiting for its subscriber (`subscription`).
//!
//! A note lives only in this table. No transcript event names it, and no `User` row lists it in `inbox_ids`, so a
//! desktop never shows it as an agent message. The `RESULTS_HEADER` row and the "Subscribed result" turn stay as they
//! were. A note never expires and holds no turn: its kind's own rules decide when it goes out.

use rusqlite::{OptionalExtension, params};

use super::inbox::{COLUMNS, read_row};
use super::{InboxRow, Reader, Store, sql};
use crate::Result;
use crate::event::{InboxRelation, InboxStatus};

/// What an inbox row holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxKind {
    /// Another session's message (`linked::inbox`): the only kind a transcript shows.
    Message,
    /// A batch of a parent's children's results, on its way or read (`linked::results`).
    Result,
    /// A subscribed session's result, waiting for its subscriber (`linked::messages`).
    Subscription,
}

impl InboxKind {
    pub fn as_str(self) -> &'static str {
        match self {
            InboxKind::Message => "message",
            InboxKind::Result => "result",
            InboxKind::Subscription => "subscription",
        }
    }
}

/// A note as a test or a diagnostic reads it ([`crate::Workbench::inbox_notes`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxNote {
    pub id: i64,
    pub sender_id: String,
    pub body: String,
    pub state: InboxStatus,
    pub reason: Option<String>,
    /// A result batch's way (`message:<seq>` or `wait:<receipt>`), or a subscribed result's status.
    pub detail: Option<String>,
    pub delivered_seq: Option<i64>,
}

impl From<InboxRow> for InboxNote {
    fn from(row: InboxRow) -> Self {
        InboxNote {
            id: row.id,
            sender_id: row.sender_id,
            body: row.body,
            state: row.state,
            reason: row.reason,
            detail: row.detail,
            delivered_seq: row.delivered_seq,
        }
    }
}

/// A note to put in an inbox.
pub(crate) struct Note<'a> {
    pub kind: InboxKind,
    pub thread_id: &'a str,
    pub sender_id: &'a str,
    pub sender_title: &'a str,
    pub relation: InboxRelation,
    pub body: &'a str,
    pub detail: Option<&'a str>,
    pub state: InboxStatus,
    pub delivered_seq: Option<i64>,
    pub at: i64,
}

impl Reader {
    /// The sessions with a note of `kind` waiting.
    pub(crate) fn note_recipients(&self, kind: InboxKind) -> Result<Vec<String>> {
        self.with(|db| {
            let mut statement = db
                .prepare_cached("select distinct thread_id from inbox where state = 'pending' and kind = ?1")
                .map_err(sql)?;
            let rows = statement.query_map([kind.as_str()], |row| row.get(0)).map_err(sql)?;
            rows.collect::<std::result::Result<Vec<_>, _>>().map_err(sql)
        })
    }

    /// The sessions with a result batch still marked on its way (`delivered`).
    pub(crate) fn note_parents_on_their_way(&self) -> Result<Vec<String>> {
        self.with(|db| {
            let mut statement = db
                .prepare_cached("select distinct thread_id from inbox where state = 'delivered' and kind = 'result'")
                .map_err(sql)?;
            let rows = statement.query_map([], |row| row.get(0)).map_err(sql)?;
            rows.collect::<std::result::Result<Vec<_>, _>>().map_err(sql)
        })
    }

    /// The oldest note of `kind` waiting for the session.
    pub(crate) fn note_next(&self, thread_id: &str, kind: InboxKind) -> Result<Option<InboxRow>> {
        self.with(|db| {
            db.prepare_cached(&format!(
                "select {COLUMNS} from inbox where thread_id = ?1 and kind = ?2 and state = 'pending' order by id \
                 limit 1"
            ))
            .map_err(sql)?
            .query_row(params![thread_id, kind.as_str()], read_row)
            .optional()
            .map_err(sql)
        })
    }

    /// How many notes of `kind` wait for the session.
    pub(crate) fn notes_waiting(&self, thread_id: &str, kind: InboxKind) -> Result<usize> {
        self.with(|db| {
            db.prepare_cached("select count(*) from inbox where thread_id = ?1 and kind = ?2 and state = 'pending'")
                .map_err(sql)?
                .query_row(params![thread_id, kind.as_str()], |row| row.get::<_, i64>(0))
                .map(|count| count as usize)
                .map_err(sql)
        })
    }

    /// Every note of `kind` the session holds, oldest first.
    pub(crate) fn notes(&self, thread_id: &str, kind: InboxKind) -> Result<Vec<InboxRow>> {
        self.with(|db| {
            let mut statement = db
                .prepare_cached(&format!(
                    "select {COLUMNS} from inbox where thread_id = ?1 and kind = ?2 order by id"
                ))
                .map_err(sql)?;
            let rows = statement
                .query_map(params![thread_id, kind.as_str()], read_row)
                .map_err(sql)?;
            rows.collect::<std::result::Result<Vec<_>, _>>().map_err(sql)
        })
    }
}

impl Store {
    /// Puts a note in an inbox. Its id.
    pub(crate) fn note_insert(&self, note: &Note<'_>) -> Result<i64> {
        self.db
            .prepare_cached(
                "insert into inbox (thread_id, sender_id, sender_title, relation, body, state, created_at, expires_at, \
                 delivered_seq, counted, kind, detail) values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10, ?11) \
                 returning id",
            )
            .map_err(sql)?
            .query_row(
                params![
                    note.thread_id,
                    note.sender_id,
                    note.sender_title,
                    note.relation.as_str(),
                    note.body,
                    note.state.as_str(),
                    note.at,
                    i64::MAX,
                    note.delivered_seq,
                    note.kind.as_str(),
                    note.detail
                ],
                |row| row.get(0),
            )
            .map_err(sql)
    }

    /// Moves note `id` from `from` to `to`. False, changing nothing, when it is no longer in `from`.
    pub(crate) fn note_set_state(
        &self,
        id: i64,
        from: InboxStatus,
        to: InboxStatus,
        reason: Option<&str>,
        delivered_seq: Option<i64>,
    ) -> Result<bool> {
        let changed = self
            .db
            .prepare_cached(
                "update inbox set state = ?3, reason = coalesce(?4, reason), delivered_seq = coalesce(?5, \
                 delivered_seq) where id = ?1 and state = ?2 and kind != 'message'",
            )
            .map_err(sql)?
            .execute(params![id, from.as_str(), to.as_str(), reason, delivered_seq])
            .map_err(sql)?;
        Ok(changed > 0)
    }

    /// Moves every note of `kind` for the session that is in `from` to `to`, keeping those whose detail is in `keep`.
    /// How many it moved.
    pub(crate) fn notes_settle(
        &self,
        thread_id: &str,
        kind: InboxKind,
        keep: &[String],
        from: InboxStatus,
        to: InboxStatus,
        reason: &str,
    ) -> Result<usize> {
        let rows: Vec<(i64, Option<String>)> = {
            let mut statement = self
                .db
                .prepare_cached("select id, detail from inbox where thread_id = ?1 and kind = ?2 and state = ?3")
                .map_err(sql)?;
            let rows = statement
                .query_map(params![thread_id, kind.as_str(), from.as_str()], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .map_err(sql)?;
            rows.collect::<std::result::Result<Vec<_>, _>>().map_err(sql)?
        };
        let mut moved = 0;
        for (id, detail) in rows {
            if detail.is_some_and(|detail| keep.contains(&detail)) {
                continue;
            }
            if self.note_set_state(id, from, to, Some(reason), None)? {
                moved += 1;
            }
        }
        Ok(moved)
    }

    /// Moves the notes of `kind` for the session whose detail is `detail` from `from` to `to`. How many it moved.
    pub(crate) fn notes_by_detail(
        &self,
        thread_id: &str,
        kind: InboxKind,
        detail: &str,
        from: InboxStatus,
        to: InboxStatus,
    ) -> Result<usize> {
        self.db
            .prepare_cached(
                "update inbox set state = ?5, reason = null where thread_id = ?1 and kind = ?2 and detail = ?3 and \
                 state = ?4",
            )
            .map_err(sql)?
            .execute(params![thread_id, kind.as_str(), detail, from.as_str(), to.as_str()])
            .map_err(sql)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::NewInbox;

    fn note<'a>(kind: InboxKind, detail: &'a str, state: InboxStatus) -> Note<'a> {
        Note {
            kind,
            thread_id: "t_lead",
            sender_id: "t_child",
            sender_title: "Child",
            relation: InboxRelation::Child,
            body: "Done.",
            detail: Some(detail),
            state,
            delivered_seq: None,
            at: 1,
        }
    }

    #[test]
    fn a_note_is_never_read_as_a_message() {
        let store = Store::in_memory().expect("store");
        let sub = store
            .note_insert(&note(InboxKind::Subscription, "completed", InboxStatus::Pending))
            .expect("note");
        let message = store
            .inbox_insert(&NewInbox {
                thread_id: "t_lead",
                sender_id: "t_peer",
                sender_title: "Peer",
                relation: InboxRelation::Peer,
                body: "Hi",
                idem_key: None,
                created_at: 1,
                expires_at: 100,
                counted: true,
                next_turn_only: false,
            })
            .expect("message");
        // The message reads see only the message; a note never expires.
        let pending = store.inbox_pending("t_lead", 10).expect("pending");
        assert_eq!(pending.iter().map(|row| row.id).collect::<Vec<_>>(), [message]);
        assert!(store.inbox_row(sub).expect("read").is_none());
        assert_eq!(store.inbox_pending_counts("t_child", "t_lead").expect("counts"), (0, 1));
        assert_eq!(store.reader().inbox_expired(i64::MAX - 1).expect("expired").len(), 1);
        // The note reads see only the note.
        let reader = store.reader();
        assert_eq!(
            reader
                .note_next("t_lead", InboxKind::Subscription)
                .expect("next")
                .map(|row| row.id),
            Some(sub)
        );
        assert_eq!(
            reader.notes_waiting("t_lead", InboxKind::Subscription).expect("count"),
            1
        );
        assert_eq!(
            reader.note_recipients(InboxKind::Subscription).expect("recipients"),
            ["t_lead"]
        );
        assert!(
            reader
                .note_recipients(InboxKind::Result)
                .expect("recipients")
                .is_empty()
        );
        assert!(
            store
                .note_set_state(sub, InboxStatus::Pending, InboxStatus::Delivered, None, Some(9))
                .expect("deliver")
        );
        assert!(
            !store
                .note_set_state(message, InboxStatus::Pending, InboxStatus::Delivered, None, None)
                .expect("a message")
        );
        let row = &reader.notes("t_lead", InboxKind::Subscription).expect("notes")[0];
        assert_eq!(
            (row.state, row.delivered_seq, row.detail.as_deref()),
            (InboxStatus::Delivered, Some(9), Some("completed"))
        );
    }

    #[test]
    fn notes_settle_by_their_way() {
        let store = Store::in_memory().expect("store");
        for detail in ["message:4", "wait:r_2", "wait:r_3"] {
            store
                .note_insert(&note(InboxKind::Result, detail, InboxStatus::Delivered))
                .expect("note");
        }
        let read = store
            .notes_by_detail(
                "t_lead",
                InboxKind::Result,
                "wait:r_2",
                InboxStatus::Delivered,
                InboxStatus::Read,
            )
            .expect("read");
        assert_eq!(read, 1);
        // Only the ways still open stay delivered.
        let cut = store
            .notes_settle(
                "t_lead",
                InboxKind::Result,
                &["message:4".to_string()],
                InboxStatus::Delivered,
                InboxStatus::Cancelled,
                "cut",
            )
            .expect("settle");
        assert_eq!(cut, 1);
        let states: Vec<_> = store
            .reader()
            .notes("t_lead", InboxKind::Result)
            .expect("notes")
            .into_iter()
            .map(|row| (row.detail.unwrap_or_default(), row.state))
            .collect();
        assert_eq!(
            states,
            [
                ("message:4".to_string(), InboxStatus::Delivered),
                ("wait:r_2".to_string(), InboxStatus::Read),
                ("wait:r_3".to_string(), InboxStatus::Cancelled),
            ]
        );
    }
}
