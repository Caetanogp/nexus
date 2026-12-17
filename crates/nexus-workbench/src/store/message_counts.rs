//! The saved message counts of each thread (`message_counts`), and the reads that feed them: the inbox rows a session
//! sent and the reports it queued. Numbers and cursors only; no row here holds a message's text.

use rusqlite::{OptionalExtension, params};

use super::{Reader, Store, sql};
use crate::Result;
use crate::event::InboxRelation;
use crate::message_counts::Sent;

pub(super) const SCHEMA: &str = "
create table if not exists message_counts (
  thread_id text primary key,
  body text not null
);
";

impl Reader {
    /// The saved counts of a thread, as JSON.
    pub(crate) fn message_counts(&self, thread_id: &str) -> Result<Option<String>> {
        self.with(|db| {
            db.prepare_cached("select body from message_counts where thread_id = ?1")
                .map_err(sql)?
                .query_row([thread_id], |row| row.get(0))
                .optional()
                .map_err(sql)
        })
    }

    /// The messages (not Nexus's notices, results or subscriptions) that `thread_id` sent other sessions, after row
    /// `after`, oldest first.
    pub(crate) fn inbox_sent_by(&self, thread_id: &str, after: i64) -> Result<Vec<Sent>> {
        self.with(|db| {
            let mut statement = db
                .prepare_cached(
                    "select id, created_at, relation from inbox where sender_id = ?1 and id > ?2 \
                     and kind = 'message' and relation != 'notice' order by id",
                )
                .map_err(sql)?;
            let rows = statement
                .query_map(params![thread_id, after], |row| {
                    let relation: String = row.get(2)?;
                    Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, relation))
                })
                .map_err(sql)?;
            let mut sent = Vec::new();
            for row in rows {
                let (id, at, relation) = row.map_err(sql)?;
                // A relation a newer workbench wrote is not one this build can place.
                if let Some(relation) = InboxRelation::parse(&relation) {
                    sent.push(Sent { id, at, relation });
                }
            }
            Ok(sent)
        })
    }

    /// The reports `thread_id` queued for its parent, after report `after`: their ids, oldest first.
    pub(crate) fn reports_by(&self, thread_id: &str, after: i64) -> Result<Vec<i64>> {
        self.with(|db| {
            let mut statement = db
                .prepare_cached("select id from linked_reports where thread_id = ?1 and id > ?2 order by id")
                .map_err(sql)?;
            let rows = statement
                .query_map(params![thread_id, after], |row| row.get(0))
                .map_err(sql)?;
            rows.collect::<std::result::Result<Vec<_>, _>>().map_err(sql)
        })
    }
}

impl Store {
    /// Saves a thread's counts, replacing the last.
    pub(crate) fn save_message_counts(&self, thread_id: &str, body: &str) -> Result<()> {
        self.db
            .prepare_cached("insert or replace into message_counts (thread_id, body) values (?1, ?2)")
            .map_err(sql)?
            .execute(params![thread_id, body])
            .map_err(sql)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::InboxStatus;
    use crate::store::{InboxKind, NewInbox, Note};

    fn message(sender: &str, relation: InboxRelation, at: i64) -> NewInbox<'_> {
        NewInbox {
            thread_id: "t_to",
            sender_id: sender,
            sender_title: "Title",
            relation,
            body: "never read here",
            idem_key: None,
            created_at: at,
            expires_at: at + 1,
            counted: true,
            next_turn_only: false,
        }
    }

    #[test]
    fn the_sent_messages_are_the_senders_own_and_leave_out_notices_and_results() {
        let temp = tempfile::tempdir().expect("dir");
        let store = Store::open(&temp.path().join("counts.sqlite3")).expect("store");
        let to_child = store
            .inbox_insert(&message("t_a", InboxRelation::Parent, 10))
            .expect("row");
        store
            .inbox_insert(&message("t_a", InboxRelation::Child, 11))
            .expect("row");
        store
            .inbox_insert(&message("t_a", InboxRelation::Notice, 12))
            .expect("row");
        store
            .inbox_insert(&message("t_b", InboxRelation::Peer, 13))
            .expect("row");
        // A child's result on its way to its parent is Nexus's own delivery, not a message the child sent.
        store
            .note_insert(&Note {
                kind: InboxKind::Result,
                thread_id: "t_a",
                sender_id: "t_a",
                sender_title: "Title",
                relation: InboxRelation::Child,
                body: "never read here",
                detail: None,
                state: InboxStatus::Pending,
                delivered_seq: None,
                at: 14,
            })
            .expect("note");
        let reader = store.reader();
        let sent = reader.inbox_sent_by("t_a", 0).expect("sent");
        assert_eq!(
            sent.iter().map(|row| (row.at, row.relation)).collect::<Vec<_>>(),
            vec![(10, InboxRelation::Parent), (11, InboxRelation::Child)]
        );
        // A cursor skips what was read.
        assert_eq!(reader.inbox_sent_by("t_a", to_child).expect("sent").len(), 1);
        assert!(reader.inbox_sent_by("t_nobody", 0).expect("sent").is_empty());
    }

    #[test]
    fn saved_counts_come_back_whole_after_a_restart() {
        let temp = tempfile::tempdir().expect("dir");
        let path = temp.path().join("counts.sqlite3");
        {
            let store = Store::open(&path).expect("store");
            assert_eq!(store.reader().message_counts("t").expect("none"), None);
            store.save_message_counts("t", "{\"seq\":3}").expect("saved");
            store.save_message_counts("t", "{\"seq\":9}").expect("replaced");
        }
        let store = Store::open(&path).expect("reopened");
        assert_eq!(
            store.reader().message_counts("t").expect("saved").as_deref(),
            Some("{\"seq\":9}")
        );
    }
}
