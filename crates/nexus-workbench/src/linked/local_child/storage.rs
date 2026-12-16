//! The local children this computer runs: one row per Gateway session (`cs_…`) with its thread here.

use rusqlite::{OptionalExtension, params};

use super::{Result, Store, sql};

pub(crate) const SCHEMA: &str = "
create table if not exists local_children (
  session_id text primary key,
  thread_id text not null unique,
  reported_seq integer not null default 0,
  reports_blocked integer not null default 0
);
";

/// Existing children keep their report cursor and pending turns.
pub(crate) fn migrate(db: &rusqlite::Connection) -> Result<()> {
    for column in ["reported_seq", "reports_blocked"] {
        let has: bool = db
            .query_row(
                "select exists(select 1 from pragma_table_info('local_children') where name=?1)",
                [column],
                |row| row.get(0),
            )
            .map_err(sql)?;
        if !has {
            db.execute_batch(&format!(
                "alter table local_children add column {column} integer not null default 0"
            ))
            .map_err(sql)?;
        }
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

    /// A refusal removes the input from the queue. Remember it before confirming so an empty poll cannot send history.
    pub(crate) fn block_child_reports(&self, session: &str, thread: &str, scope: &str) -> Result<()> {
        let changed = self
            .db
            .execute(
                "update local_children set reports_blocked=1 where session_id=?1 and thread_id=?2
             and not exists(select 1 from threads where id=?2 and scope<>?3)",
                params![session, thread, scope],
            )
            .map_err(sql)?;
        if changed != 1 {
            return Err("The local session mapping changed.".into());
        }
        Ok(())
    }

    /// After a fresh lease, recheck the saved identity in the write that releases the pending turn.
    pub(crate) fn resume_child_reports(
        &self,
        session: &str,
        thread: &str,
        scope: &str,
        agent: super::SessionAgent,
        via: super::Via,
    ) -> Result<()> {
        let changed = self
            .db
            .execute(
                "update local_children set reports_blocked=0 where session_id=?1 and thread_id=?2
             and exists(select 1 from threads where id=?2 and scope=?3 and agent=?4 and via=?5)",
                params![session, thread, scope, agent.as_str(), via.as_str()],
            )
            .map_err(sql)?;
        if changed != 1 {
            return Err("The local session identity changed.".into());
        }
        Ok(())
    }

    /// Only children eligible to report their pending turn.
    pub(crate) fn reporting_children(&self) -> Result<Vec<LocalChildRow>> {
        let mut statement = self
            .db
            .prepare_cached("select session_id, thread_id, reported_seq from local_children where reports_blocked=0 order by session_id")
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

    pub(crate) fn child_mapping(&self, session: &str) -> Result<Option<(String, bool)>> {
        self.db
            .query_row(
                "select thread_id,reports_blocked from local_children where session_id=?1",
                [session],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(sql)
    }

    /// The thread this computer runs Gateway session `session` as, when it is a local child here.
    pub(crate) fn thread_of_local_child(&self, session: &str) -> Result<Option<String>> {
        Ok(self.child_mapping(session)?.map(|(id, _)| id))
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
