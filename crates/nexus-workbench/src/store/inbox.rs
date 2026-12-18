//! The `inbox` table: each session's messages from other sessions, saved until they are delivered, cancelled or
//! expired (`linked::inbox`). A row's id is its `InboxId`, the `message_id` its sender holds.
//!
//! Reads that decide a write run on the store's own connection, inside [`Store::atomically`], so the decision and the
//! write see the same rows.
//!
//! Every read here is of messages (`kind = 'message'`). The table's other rows, results and subscriptions, are
//! `inbox_notes.rs`'s.

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{Reader, Store, sql};
use crate::Result;
use crate::event::{InboxRelation, InboxStatus};

pub(super) const SCHEMA: &str = "
create table if not exists inbox (
  id integer primary key,
  thread_id text not null,
  sender_id text not null,
  sender_title text not null,
  relation text not null,
  body text not null,
  idem_key text,
  state text not null,
  reason text,
  created_at integer not null,
  expires_at integer not null,
  delivered_seq integer,
  counted integer not null default 1,
  unique (sender_id, thread_id, idem_key)
);
create index if not exists inbox_pending on inbox (thread_id, state, id);
create index if not exists inbox_expiry on inbox (state, expires_at);
";

pub(super) const COLUMNS: &str = "id, thread_id, sender_id, sender_title, relation, body, idem_key, state, reason, \
                                  created_at, expires_at, delivered_seq, counted, detail";

const NEXT_TURN: &str = "next_turn";

/// One inbox message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InboxRow {
    pub id: i64,
    /// The recipient.
    pub thread_id: String,
    pub sender_id: String,
    /// The sender's title when it sent the message: the frame names it.
    pub sender_title: String,
    pub relation: InboxRelation,
    pub body: String,
    pub idem_key: Option<String>,
    pub state: InboxStatus,
    pub reason: Option<String>,
    pub created_at: i64,
    pub expires_at: i64,
    pub delivered_seq: Option<i64>,
    /// It holds an automatic turn, given back when it is cancelled or expires.
    pub counted: bool,
    /// What a note keeps beside its body (`inbox_notes.rs`), or a message reserved for the inbox pump.
    pub detail: Option<String>,
}

/// A message to put in a recipient's inbox.
pub(crate) struct NewInbox<'a> {
    pub thread_id: &'a str,
    pub sender_id: &'a str,
    pub sender_title: &'a str,
    pub relation: InboxRelation,
    pub body: &'a str,
    /// The sender's key: a second send with it finds this message ([`Reader::inbox_keyed`]).
    pub idem_key: Option<&'a str>,
    pub created_at: i64,
    pub expires_at: i64,
    pub counted: bool,
    pub next_turn_only: bool,
}

pub(super) fn read_row(row: &Row<'_>) -> rusqlite::Result<InboxRow> {
    let relation: String = row.get(4)?;
    let state: String = row.get(7)?;
    Ok(InboxRow {
        id: row.get(0)?,
        thread_id: row.get(1)?,
        sender_id: row.get(2)?,
        sender_title: row.get(3)?,
        // A value a newer workbench wrote reads as the safest one: a peer's request, and no longer waiting.
        relation: InboxRelation::parse(&relation).unwrap_or(InboxRelation::Peer),
        body: row.get(5)?,
        idem_key: row.get(6)?,
        state: InboxStatus::parse(&state).unwrap_or(InboxStatus::Expired),
        reason: row.get(8)?,
        created_at: row.get(9)?,
        expires_at: row.get(10)?,
        delivered_seq: row.get(11)?,
        counted: row.get(12)?,
        detail: row.get(13)?,
    })
}

fn row(db: &Connection, id: i64) -> Result<Option<InboxRow>> {
    db.prepare_cached(&format!(
        "select {COLUMNS} from inbox where id = ?1 and kind = 'message'"
    ))
    .map_err(sql)?
    .query_row([id], read_row)
    .optional()
    .map_err(sql)
}

fn pending(db: &Connection, thread_id: &str, limit: usize, include_next_turn: bool) -> Result<Vec<InboxRow>> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut statement = db
        .prepare_cached(&format!(
            "select {COLUMNS} from inbox where thread_id = ?1 and state = 'pending' and kind = 'message' \
             and delivered_seq is null and (?3 or detail is not ?4) order by (detail is ?4) desc, id limit ?2"
        ))
        .map_err(sql)?;
    let rows = statement
        .query_map(params![thread_id, limit, include_next_turn, NEXT_TURN], read_row)
        .map_err(sql)?;
    rows.collect::<std::result::Result<Vec<_>, _>>().map_err(sql)
}

fn expired(db: &Connection, now: i64) -> Result<Vec<InboxRow>> {
    let mut statement = db
        .prepare_cached(&format!(
            "select {COLUMNS} from inbox where state = 'pending' and delivered_seq is null and expires_at <= ?1 \
             and kind = 'message' order by id"
        ))
        .map_err(sql)?;
    let rows = statement.query_map([now], read_row).map_err(sql)?;
    rows.collect::<std::result::Result<Vec<_>, _>>().map_err(sql)
}

impl Reader {
    pub(crate) fn inbox_row(&self, id: i64) -> Result<Option<InboxRow>> {
        self.with(|db| row(db, id))
    }

    /// The sessions with a message waiting in their inbox.
    pub(crate) fn inbox_recipients(&self) -> Result<Vec<String>> {
        self.with(|db| {
            let mut statement = db
                .prepare_cached("select distinct thread_id from inbox where state = 'pending' and kind = 'message'")
                .map_err(sql)?;
            let rows = statement.query_map([], |row| row.get(0)).map_err(sql)?;
            rows.collect::<std::result::Result<Vec<_>, _>>().map_err(sql)
        })
    }

    /// The message `sender_id` sent `thread_id` with key `key`, in any state, while its time to live runs at `now`. A
    /// key older than that names nothing: [`Store::inbox_insert`] gives it to the new message.
    pub(crate) fn inbox_keyed(
        &self,
        sender_id: &str,
        thread_id: &str,
        key: &str,
        now: i64,
    ) -> Result<Option<InboxRow>> {
        self.with(|db| {
            db.prepare_cached(&format!(
                "select {COLUMNS} from inbox where sender_id = ?1 and thread_id = ?2 and idem_key = ?3 \
                 and kind = 'message' and expires_at > ?4"
            ))
            .map_err(sql)?
            .query_row(params![sender_id, thread_id, key, now], read_row)
            .optional()
            .map_err(sql)
        })
    }

    /// Whether a message waits in the session's inbox.
    pub(crate) fn inbox_waiting(&self, thread_id: &str) -> Result<bool> {
        self.with(|db| pending(db, thread_id, 1, true).map(|rows| !rows.is_empty()))
    }

    /// Waiting messages whose time ran out by `now`.
    pub(crate) fn inbox_expired(&self, now: i64) -> Result<Vec<InboxRow>> {
        self.with(|db| expired(db, now))
    }
}

impl Store {
    /// Runs `write` in one transaction: every row it writes is saved, or none is.
    pub(crate) fn atomically<T>(&self, write: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        self.db.execute_batch("begin immediate").map_err(sql)?;
        match write(self) {
            Ok(value) => match self.db.execute_batch("commit") {
                Ok(()) => Ok(value),
                Err(error) => {
                    let _ = self.db.execute_batch("rollback");
                    Err(sql(error))
                }
            },
            Err(error) => {
                let _ = self.db.execute_batch("rollback");
                Err(error)
            }
        }
    }

    /// Puts a message in an inbox as `pending`. Its id. Its key, if any, leaves the sender's message to this target
    /// whose time to live ran out: the table keeps one message per key ([`Reader::inbox_keyed`]).
    pub(crate) fn inbox_insert(&self, new: &NewInbox<'_>) -> Result<i64> {
        if let Some(key) = new.idem_key {
            self.db
                .prepare_cached(
                    "update inbox set idem_key = null where sender_id = ?1 and thread_id = ?2 and idem_key = ?3 \
                     and expires_at <= ?4",
                )
                .map_err(sql)?
                .execute(params![new.sender_id, new.thread_id, key, new.created_at])
                .map_err(sql)?;
        }
        self.db
            .prepare_cached(
                "insert into inbox (thread_id, sender_id, sender_title, relation, body, idem_key, state, created_at, \
                 expires_at, counted, detail) values (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8, ?9, ?10) returning id",
            )
            .map_err(sql)?
            .query_row(
                params![
                    new.thread_id,
                    new.sender_id,
                    new.sender_title,
                    new.relation.as_str(),
                    new.body,
                    new.idem_key,
                    new.created_at,
                    new.expires_at,
                    new.counted,
                    new.next_turn_only.then_some(NEXT_TURN)
                ],
                |row| row.get(0),
            )
            .map_err(sql)
    }

    pub(crate) fn inbox_row(&self, id: i64) -> Result<Option<InboxRow>> {
        row(&self.db, id)
    }

    pub(crate) fn inbox_release_next_turn(&self, id: i64) -> Result<()> {
        self.db
            .execute(
                "update inbox set detail = null where id = ?1 and kind = 'message' and state = 'pending' and detail = ?2",
                params![id, NEXT_TURN],
            )
            .map_err(sql)?;
        Ok(())
    }

    /// Messages for the pump, with reserved messages first and the oldest first within each group.
    pub(crate) fn inbox_pending(&self, thread_id: &str, limit: usize) -> Result<Vec<InboxRow>> {
        pending(&self.db, thread_id, limit, true)
    }

    /// The messages carried by one logged prompt.
    pub(crate) fn inbox_delivered_by(&self, thread_id: &str, seq: i64) -> Result<Vec<InboxRow>> {
        let mut query = self.db.prepare_cached(&format!(
            "select {COLUMNS} from inbox where thread_id = ?1 and state = 'delivered' and delivered_seq = ?2 order by id"
        )).map_err(sql)?;
        let rows = query.query_map(params![thread_id, seq], read_row).map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    /// The oldest messages available to an agent that calls inbox_read during its turn.
    pub(crate) fn inbox_pullable(&self, thread_id: &str, limit: usize) -> Result<Vec<InboxRow>> {
        pending(&self.db, thread_id, limit, false)
    }

    pub(crate) fn inbox_has_older_pending(&self, thread_id: &str, sender_id: &str, id: i64) -> Result<bool> {
        self.db
            .prepare_cached(
                "select exists(select 1 from inbox where thread_id = ?1 and sender_id = ?2 and id < ?3 \
                 and state = 'pending' and kind = 'message')",
            )
            .map_err(sql)?
            .query_row(params![thread_id, sender_id, id], |row| row.get(0))
            .map_err(sql)
    }

    /// How many messages wait from `sender_id` to `thread_id`, and to `thread_id` from anyone.
    pub(crate) fn inbox_pending_counts(&self, sender_id: &str, thread_id: &str) -> Result<(usize, usize)> {
        self.db
            .prepare_cached(
                "select coalesce(sum(sender_id = ?1), 0), count(*) from inbox where thread_id = ?2 and state = 'pending' \
                 and kind = 'message'",
            )
            .map_err(sql)?
            .query_row(params![sender_id, thread_id], |row| {
                Ok((row.get::<_, i64>(0)? as usize, row.get::<_, i64>(1)? as usize))
            })
            .map_err(sql)
    }

    /// Moves message `id` from state `from` to `to`. False, changing nothing, when it is no longer in `from`.
    pub(crate) fn inbox_set_state(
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
                "update inbox set state = ?3, reason = ?4, delivered_seq = ?5 where id = ?1 and state = ?2 \
                 and (?2 != 'pending' or delivered_seq is null)",
            )
            .map_err(sql)?
            .execute(params![id, from.as_str(), to.as_str(), reason, delivered_seq])
            .map_err(sql)?;
        Ok(changed > 0)
    }

    /// Claims a pullable message for a steer. A reservation belongs to the next turn.
    pub(crate) fn inbox_claim_steer(&self, id: i64, seq: i64) -> Result<bool> {
        self.db
            .prepare_cached(
                "update inbox set delivered_seq = ?2 where id = ?1 and state = 'pending' and kind = 'message' \
                 and delivered_seq is null and detail is not ?3",
            )
            .map_err(sql)?
            .execute(params![id, seq, NEXT_TURN])
            .map(|changed| changed > 0)
            .map_err(sql)
    }

    /// Releases a pending steer's carrier, or commits its delivery.
    pub(crate) fn inbox_settle_steer(&self, id: i64, seq: i64, taken: bool) -> Result<()> {
        let (state, carrier) = if taken {
            (InboxStatus::Delivered, Some(seq))
        } else {
            (InboxStatus::Pending, None)
        };
        self.db
            .prepare_cached(
                "update inbox set state = ?3, delivered_seq = ?4 where id = ?1 and state = 'pending' \
                 and delivered_seq = ?2",
            )
            .map_err(sql)?
            .execute(params![id, seq, state.as_str(), carrier])
            .map_err(sql)?;
        Ok(())
    }

    /// Carriers still awaiting admission when the workbench last closed.
    pub(crate) fn inbox_steer_claims(&self) -> Result<Vec<InboxRow>> {
        let mut statement = self
            .db
            .prepare_cached(&format!(
                "select {COLUMNS} from inbox where state = 'pending' and delivered_seq is not null and kind = 'message'"
            ))
            .map_err(sql)?;
        let rows = statement.query_map([], read_row).map_err(sql)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(sql)
    }

    /// Rewrites waiting message `id`. False when it no longer waits.
    pub(crate) fn inbox_set_body(&self, id: i64, body: &str) -> Result<bool> {
        let changed = self
            .db
            .prepare_cached("update inbox set body = ?2 where id = ?1 and state = 'pending' and delivered_seq is null")
            .map_err(sql)?
            .execute(params![id, body])
            .map_err(sql)?;
        Ok(changed > 0)
    }

    /// Deletes the rows made before `before` that ended: delivered, read, cancelled or expired. A result note that
    /// is `delivered` is still on its way (`inbox_notes.rs`), so it stays. How many went.
    pub(crate) fn inbox_prune(&self, before: i64) -> Result<usize> {
        self.db
            .prepare_cached(
                "delete from inbox where created_at < ?1 and (state in ('read', 'cancelled', 'expired') \
                 or (state = 'delivered' and kind != 'result'))",
            )
            .map_err(sql)?
            .execute([before])
            .map_err(sql)
    }

    /// Message `id` holds no automatic turn any more. Whether it held one.
    pub(crate) fn inbox_uncount(&self, id: i64) -> Result<bool> {
        let changed = self
            .db
            .prepare_cached("update inbox set counted = 0 where id = ?1 and counted = 1")
            .map_err(sql)?
            .execute([id])
            .map_err(sql)?;
        Ok(changed > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new<'a>(sender: &'a str, target: &'a str, body: &'a str) -> NewInbox<'a> {
        NewInbox {
            thread_id: target,
            sender_id: sender,
            sender_title: "Sender",
            relation: InboxRelation::Peer,
            body,
            idem_key: None,
            created_at: 1,
            expires_at: 100,
            counted: true,
            next_turn_only: false,
        }
    }

    #[test]
    fn a_redirect_has_space_in_the_next_batch_and_cannot_be_pulled() {
        let store = Store::in_memory().expect("store");
        let message = |next_turn_only| NewInbox {
            next_turn_only,
            ..new("t_a", "t_b", "Hi")
        };
        let older = store.inbox_insert(&message(false)).expect("insert normal message");
        let redirect = store.inbox_insert(&message(true)).expect("insert reserved message");
        assert_eq!(store.inbox_pending("t_b", 1).expect("pump batch")[0].id, redirect);
        let pulled = store.inbox_pullable("t_b", 10).expect("pull batch");
        assert_eq!(pulled.iter().map(|row| row.id).collect::<Vec<_>>(), [older]);
    }

    #[test]
    fn releasing_an_inbox_reservation_restores_pull_order() {
        let store = Store::in_memory().expect("store");
        let first = store
            .inbox_insert(&NewInbox {
                next_turn_only: true,
                ..new("parent", "child", "first")
            })
            .expect("insert reserved message");
        let second = store
            .inbox_insert(&new("parent", "child", "second"))
            .expect("insert normal message");
        assert_eq!(store.inbox_pullable("child", 1).expect("pull batch")[0].id, second);
        store.inbox_release_next_turn(first).expect("release reservation");
        let pulled = store.inbox_pullable("child", 2).expect("pull batch");
        assert_eq!(pulled.iter().map(|row| row.id).collect::<Vec<_>>(), [first, second]);
    }

    #[test]
    fn a_key_names_one_message_per_sender_and_target() {
        let store = Store::in_memory().expect("store");
        let keyed = NewInbox {
            idem_key: Some("k1"),
            ..new("t_a", "t_b", "Hi")
        };
        let id = store.inbox_insert(&keyed).expect("insert");
        // The same key again is refused by the table; the sender finds the first one instead.
        assert!(store.inbox_insert(&keyed).is_err());
        let found = store
            .reader()
            .inbox_keyed("t_a", "t_b", "k1", 1)
            .expect("read")
            .expect("row");
        assert_eq!((found.id, found.idem_key.as_deref()), (id, Some("k1")));
        // Another sender, another target, or no key: each is its own message.
        store
            .inbox_insert(&NewInbox {
                idem_key: Some("k1"),
                ..new("t_c", "t_b", "Hi")
            })
            .expect("another sender");
        store
            .inbox_insert(&NewInbox {
                idem_key: Some("k1"),
                ..new("t_a", "t_d", "Hi")
            })
            .expect("another target");
        store.inbox_insert(&new("t_a", "t_b", "Hi")).expect("no key");
        store.inbox_insert(&new("t_a", "t_b", "Hi")).expect("no key again");
        assert!(
            store
                .reader()
                .inbox_keyed("t_a", "t_b", "k2", 1)
                .expect("read")
                .is_none()
        );
    }

    #[test]
    fn a_key_past_its_time_to_live_names_a_new_message() -> Result<()> {
        let store = Store::in_memory()?;
        let keyed = |created_at| NewInbox {
            idem_key: Some("k1"),
            created_at,
            expires_at: created_at + 100,
            ..new("t_a", "t_b", "Hi")
        };
        let old = store.inbox_insert(&keyed(1))?;
        let reader = store.reader();
        assert_eq!(
            reader.inbox_keyed("t_a", "t_b", "k1", 100)?.map(|row| row.id),
            Some(old)
        );
        assert!(reader.inbox_keyed("t_a", "t_b", "k1", 101)?.is_none());
        // Reused after its time to live, the key names the new message; the old one keeps its row.
        let new = store.inbox_insert(&keyed(101))?;
        assert_eq!(
            reader.inbox_keyed("t_a", "t_b", "k1", 101)?.map(|row| row.id),
            Some(new)
        );
        assert_eq!(store.inbox_row(old)?.map(|row| row.idem_key), Some(None));
        Ok(())
    }

    #[test]
    fn a_message_waits_until_one_state_change_takes_it() {
        let store = Store::in_memory().expect("store");
        let id = store.inbox_insert(&new("t_a", "t_b", "Hi")).expect("insert");
        let row = store.inbox_row(id).expect("read").expect("row");
        assert_eq!(
            (row.state, row.relation, row.counted),
            (InboxStatus::Pending, InboxRelation::Peer, true)
        );
        assert_eq!(store.inbox_pending_counts("t_a", "t_b").expect("counts"), (1, 1));
        assert_eq!(store.inbox_pending_counts("t_c", "t_b").expect("counts"), (0, 1));
        assert!(store.inbox_set_body(id, "Hello").expect("edit"));
        assert!(
            store
                .inbox_set_state(id, InboxStatus::Pending, InboxStatus::Delivered, None, Some(7))
                .expect("deliver")
        );
        // A second change from pending finds it gone: it is delivered once.
        assert!(
            !store
                .inbox_set_state(id, InboxStatus::Pending, InboxStatus::Cancelled, Some("sender"), None)
                .expect("cancel")
        );
        assert!(!store.inbox_set_body(id, "Too late").expect("edit"));
        let row = store.inbox_row(id).expect("read").expect("row");
        assert_eq!(
            (row.state, row.delivered_seq, row.body.as_str()),
            (InboxStatus::Delivered, Some(7), "Hello")
        );
        assert!(store.inbox_pending("t_b", 10).expect("pending").is_empty());
        assert!(store.inbox_uncount(id).expect("uncount"));
        assert!(!store.inbox_uncount(id).expect("uncount"));
    }

    #[test]
    fn a_claimed_steer_stays_pending_and_cannot_be_taken_twice() -> Result<()> {
        let store = Store::in_memory()?;
        let id = store.inbox_insert(&new("t_a", "t_b", "Hi"))?;
        assert!(store.inbox_claim_steer(id, 7)?);
        assert!(store.inbox_has_older_pending("t_b", "t_a", id + 1)?);
        assert!(store.inbox_pullable("t_b", 10)?.is_empty());
        let row = store.inbox_row(id)?.expect("row");
        assert_eq!((row.state, row.delivered_seq), (InboxStatus::Pending, Some(7)));
        assert!(store.inbox_pending("t_b", 10)?.is_empty());
        assert!(!store.inbox_set_body(id, "Rewrite")?);
        assert!(!store.inbox_set_state(id, InboxStatus::Pending, InboxStatus::Cancelled, None, None)?);
        assert_eq!(store.inbox_steer_claims()?.len(), 1);

        store.inbox_settle_steer(id, 7, false)?;
        assert_eq!(store.inbox_pending("t_b", 10)?.len(), 1);
        assert!(store.inbox_claim_steer(id, 8)?);
        store.inbox_settle_steer(id, 8, true)?;
        let row = store.inbox_row(id)?.expect("row");
        assert_eq!((row.state, row.delivered_seq), (InboxStatus::Delivered, Some(8)));
        assert!(store.inbox_steer_claims()?.is_empty());
        Ok(())
    }

    #[test]
    fn a_failed_transaction_leaves_no_row() {
        let store = Store::in_memory().expect("store");
        let failed: Result<()> = store.atomically(|store| {
            store.inbox_insert(&new("t_a", "t_b", "Hi"))?;
            Err("refused".into())
        });
        assert!(failed.is_err());
        assert!(store.inbox_pending("t_b", 10).expect("pending").is_empty());
        let id = store
            .atomically(|store| store.inbox_insert(&new("t_a", "t_b", "Hi")))
            .expect("commit");
        assert_eq!(store.inbox_pending("t_b", 10).expect("pending")[0].id, id);
        assert_eq!(store.reader().inbox_recipients().expect("recipients"), ["t_b"]);
        assert_eq!(store.reader().inbox_expired(100).expect("expired").len(), 1);
        assert!(store.reader().inbox_expired(99).expect("expired").is_empty());
    }

    #[test]
    fn a_prune_deletes_only_old_rows_that_ended() -> Result<()> {
        use crate::store::{InboxKind, Note};
        let store = Store::in_memory()?;
        let message = |state: InboxStatus, at: i64| -> Result<i64> {
            let id = store.inbox_insert(&NewInbox {
                created_at: at,
                ..new("t_a", "t_b", "Hi")
            })?;
            if state != InboxStatus::Pending {
                store.inbox_set_state(id, InboxStatus::Pending, state, None, None)?;
            }
            Ok(id)
        };
        let note = |kind: InboxKind, state: InboxStatus| {
            store.note_insert(&Note {
                kind,
                thread_id: "t_b",
                sender_id: "t_a",
                sender_title: "A",
                relation: InboxRelation::Child,
                body: "Done.",
                detail: Some("wait:r_1"),
                state,
                delivered_seq: None,
                at: 1,
            })
        };
        let waiting = message(InboxStatus::Pending, 1)?;
        let steered = message(InboxStatus::Pending, 1)?;
        store.inbox_claim_steer(steered, 4)?;
        let young = message(InboxStatus::Delivered, 50)?;
        let on_its_way = note(InboxKind::Result, InboxStatus::Delivered)?;
        for state in [
            InboxStatus::Delivered,
            InboxStatus::Read,
            InboxStatus::Cancelled,
            InboxStatus::Expired,
        ] {
            message(state, 1)?;
        }
        note(InboxKind::Result, InboxStatus::Read)?;
        note(InboxKind::Subscription, InboxStatus::Delivered)?;

        assert_eq!(store.inbox_prune(10)?, 6);
        let left: Vec<i64> = store
            .db
            .prepare("select id from inbox order by id")
            .map_err(sql)?
            .query_map([], |row| row.get(0))
            .map_err(sql)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql)?;
        assert_eq!(left, [waiting, steered, young, on_its_way]);
        Ok(())
    }
}
