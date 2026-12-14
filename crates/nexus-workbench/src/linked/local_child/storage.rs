//! The local children this computer runs: one row per Gateway session (`cs_…`) with its thread here.

use rusqlite::{OptionalExtension, params};

use super::{Result, Store, sql};

pub(crate) const SCHEMA: &str = "
create table if not exists local_children (
  session_id text primary key,
  thread_id text not null unique,
  reported_seq integer not null default 0
);
";

/// A table made before turns were reported gets the mark, with no turn reported.
pub(crate) fn migrate(db: &rusqlite::Connection) -> Result<()> {
    let has: i64 = db
        .query_row(
            "select count(*) from pragma_table_info('local_children') where name = 'reported_seq'",
            [],
            |row| row.get(0),
        )
        .map_err(sql)?;
    if has == 0 {
        db.execute_batch("alter table local_children add column reported_seq integer not null default 0")
            .map_err(sql)?;
    }
    Ok(())
}

/// A local child as this computer keeps it: its Gateway session, its thread here, and the last turn end it reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalChildRow {
    pub session_id: String,
    pub thread_id: String,
    pub reported_seq: i64,
}

impl Store {
    /// Keeps that Gateway session `session` runs as thread `thread`. A second write changes nothing.
    pub(crate) fn set_local_child(&self, session: &str, thread: &str) -> Result<()> {
        self.db
            .execute(
                "insert or ignore into local_children (session_id, thread_id) values (?1, ?2)",
                params![session, thread],
            )
            .map_err(sql)?;
        Ok(())
    }

    /// Every local child this computer runs.
    pub(crate) fn local_children(&self) -> Result<Vec<LocalChildRow>> {
        let mut statement = self
            .db
            .prepare_cached("select session_id, thread_id, reported_seq from local_children order by session_id")
            .map_err(sql)?;
        let rows = statement
            .query_map([], |row| {
                Ok(LocalChildRow {
                    session_id: row.get(0)?,
                    thread_id: row.get(1)?,
                    reported_seq: row.get(2)?,
                })
            })
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)
    }

    /// Gateway took the turn that ended at `seq`. Never moves back.
    pub(crate) fn set_local_child_reported(&self, session: &str, seq: i64) -> Result<()> {
        self.db
            .execute(
                "update local_children set reported_seq = max(reported_seq, ?2) where session_id = ?1",
                params![session, seq],
            )
            .map_err(sql)?;
        Ok(())
    }

    /// The thread this computer runs Gateway session `session` as, when it is a local child here.
    pub(crate) fn thread_of_local_child(&self, session: &str) -> Result<Option<String>> {
        self.db
            .query_row(
                "select thread_id from local_children where session_id = ?1",
                [session],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)
    }

    /// The Gateway session thread `thread` runs as, when it is a local child.
    pub(crate) fn local_child_session(&self, thread: &str) -> Result<Option<String>> {
        self.db
            .query_row(
                "select session_id from local_children where thread_id = ?1",
                [thread],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)
    }
}
