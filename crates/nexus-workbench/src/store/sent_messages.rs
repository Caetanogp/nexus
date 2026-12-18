//! The ids of the messages the person sent each session (sent_messages.rs), with the seq of the `User` row that
//! logged each one. A row is written in the transaction that logs its message ([`crate::send_once`]), so an id is
//! here exactly when its message is in the log.

use rusqlite::{OptionalExtension, params};

use super::{Store, sql};
use crate::Result;

pub(super) const SCHEMA: &str = "
create table if not exists sent_messages (
  thread_id text not null,
  message_id text not null,
  seq integer not null,
  at integer not null,
  primary key (thread_id, message_id)
);
create index if not exists sent_messages_at on sent_messages (at);
";

/// How long an id is kept: far longer than any sender retries a lost answer.
const KEEP_MS: i64 = 7 * 24 * 60 * 60 * 1000;

impl Store {
    /// The seq of the `User` row that logged message `message_id` in session `thread_id`, if one did.
    pub(crate) fn sent_seq(&self, thread_id: &str, message_id: &str) -> Result<Option<i64>> {
        self.db
            .prepare_cached("select seq from sent_messages where thread_id = ?1 and message_id = ?2")
            .map_err(sql)?
            .query_row(params![thread_id, message_id], |row| row.get(0))
            .optional()
            .map_err(sql)
    }

    /// Notes that row `seq`, logged at `at`, carries message `message_id`. Ids older than [`KEEP_MS`] are forgotten
    /// first. Run it in the transaction that logs the row.
    pub(crate) fn keep_sent(&self, thread_id: &str, message_id: &str, seq: i64, at: i64) -> Result<()> {
        self.db
            .execute("delete from sent_messages where at < ?1", [at - KEEP_MS])
            .map_err(sql)?;
        self.db
            .execute(
                "insert into sent_messages (thread_id, message_id, seq, at) values (?1, ?2, ?3, ?4)",
                params![thread_id, message_id, seq, at],
            )
            .map(drop)
            .map_err(sql)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_names_one_message_per_session_for_a_week() -> Result<()> {
        let store = Store::in_memory()?;
        store.keep_sent("t1", "m1", 4, 10)?;
        assert_eq!(store.sent_seq("t1", "m1")?, Some(4));
        assert_eq!(store.sent_seq("t2", "m1")?, None, "another session's id is its own");
        store.keep_sent("t2", "m2", 7, 10 + KEEP_MS + 1)?;
        assert_eq!(store.sent_seq("t1", "m1")?, None, "forgotten after a week");
        Ok(())
    }
}
