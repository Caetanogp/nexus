//! The person's messages that their agent has not been given yet (queued_turns.rs), by the seq of their `User` row.
//!
//! A row is written in the transaction that logs its message ([`crate::queued_turns`]), and deleted when the agent is
//! given the message, or when it is cancelled or dropped. So a host that dies keeps every message it owed its agent,
//! and its next start queues them again. `LiveState::turns` stays the running order; this table only survives it.

use rusqlite::params;

use super::{Store, sql};
use crate::Result;

pub(super) const SCHEMA: &str = "
create table if not exists queued_turns (
  thread_id text not null,
  seq integer not null,
  at integer not null,
  primary key (thread_id, seq)
);
";

/// A message owed to the agent: the seq of its `User` row, and when it was logged.
pub(crate) type Owed = (i64, i64);

impl Store {
    /// Notes that the agent of session `thread_id` is owed message `seq`, logged at `at`. Run it in the transaction
    /// that logs the message.
    pub(crate) fn owe_turn(&self, thread_id: &str, seq: i64, at: i64) -> Result<()> {
        self.db
            .execute(
                "insert or ignore into queued_turns (thread_id, seq, at) values (?1, ?2, ?3)",
                params![thread_id, seq, at],
            )
            .map(drop)
            .map_err(sql)
    }

    /// Message `seq` is no longer owed: given to the agent, cancelled or dropped. Whether it was owed.
    pub(crate) fn settle_turn(&self, thread_id: &str, seq: i64) -> Result<bool> {
        self.db
            .execute(
                "delete from queued_turns where thread_id = ?1 and seq = ?2",
                params![thread_id, seq],
            )
            .map(|deleted| deleted > 0)
            .map_err(sql)
    }

    /// Every session's owed messages: its id, and each message's seq and when it was logged, oldest first.
    pub(crate) fn owed_turns(&self) -> Result<Vec<(String, Vec<Owed>)>> {
        let mut statement = self
            .db
            .prepare_cached("select thread_id, seq, at from queued_turns order by thread_id, seq")
            .map_err(sql)?;
        let rows = statement
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?)))
            .map_err(sql)?;
        let mut owed: Vec<(String, Vec<Owed>)> = Vec::new();
        for row in rows {
            let (thread_id, seq, at) = row.map_err(sql)?;
            match owed.last_mut() {
                Some((last, seqs)) if *last == thread_id => seqs.push((seq, at)),
                _ => owed.push((thread_id, vec![(seq, at)])),
            }
        }
        Ok(owed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_owed_message_is_settled_once() -> Result<()> {
        let store = Store::in_memory()?;
        store.owe_turn("t1", 5, 10)?;
        store.owe_turn("t1", 3, 10)?;
        store.owe_turn("t2", 4, 10)?;
        assert_eq!(
            store.owed_turns()?,
            [("t1".into(), vec![(3, 10), (5, 10)]), ("t2".into(), vec![(4, 10)])]
        );
        assert!(store.settle_turn("t1", 3)?);
        assert!(!store.settle_turn("t1", 3)?, "settled already");
        assert_eq!(
            store.owed_turns()?,
            [("t1".into(), vec![(5, 10)]), ("t2".into(), vec![(4, 10)])]
        );
        Ok(())
    }
}
