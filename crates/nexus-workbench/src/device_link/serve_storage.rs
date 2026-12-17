//! What the `serve` socket reads and keeps (`device_link/serve.rs`): this account's synced sessions with what their
//! list row shows, and the sessions this computer put on the session server. No content is kept here: events go up
//! as the device link reads them (`device_link/storage.rs`).

use rusqlite::params;

use super::{Result, Store, sql};
use crate::session_sync::Identity;

pub(super) const SCHEMA: &str = "
create table if not exists session_server_sessions (
  scope text not null, owner text not null, sync_id text not null, local text not null,
  server_id text not null, sealed_deleted integer not null default 0,
  primary key(scope,owner,sync_id)
);
";

/// One synced session as the `serve` socket sends it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Served {
    pub local: String,
    pub sync_id: String,
    pub title: String,
    pub agent: String,
    pub model: Option<String>,
    pub status: String,
    pub archived: bool,
    pub updated_at: i64,
    pub project_name: String,
    pub project_path: String,
    /// The highest local event number, 0 for none.
    pub last: i64,
}

/// A session this computer put on the session server.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Kept {
    pub sync_id: String,
    pub local: String,
    /// The session's id on the server: its sync id, or a new one after a `seq_conflict`.
    pub server_id: String,
    /// Its sealed copy in Gateway is deleted (`device_link/serve/migrate.rs`).
    pub sealed_deleted: bool,
}

impl Store {
    /// `identity`'s synced sessions in this store.
    pub(crate) fn served(&self, identity: &Identity) -> Result<Vec<Served>> {
        let mut statement = self
            .db
            .prepare(
                "select s.thread_id, s.sync_id, t.title, t.agent, t.model, t.status, t.archived, t.updated_at,
                   coalesce(p.name, ''), coalesce(p.path, ''),
                   coalesce((select max(e.seq) from events e where e.thread_id = s.thread_id), 0)
                 from eligible_bindings s join threads t on t.id = s.thread_id and t.scope = s.scope
                 left join projects p on p.id = t.project_id
                 where s.scope = ?1 and s.owner = ?2",
            )
            .map_err(sql)?;
        let rows = statement
            .query_map(params![identity.scope, identity.user], |row| {
                Ok(Served {
                    local: row.get(0)?,
                    sync_id: row.get(1)?,
                    title: row.get(2)?,
                    agent: row.get(3)?,
                    model: row.get(4)?,
                    status: row.get(5)?,
                    archived: row.get(6)?,
                    updated_at: row.get(7)?,
                    project_name: row.get(8)?,
                    project_path: row.get(9)?,
                    last: row.get(10)?,
                })
            })
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    /// The sessions this computer put on the session server for `identity`.
    pub(crate) fn kept(&self, identity: &Identity) -> Result<Vec<Kept>> {
        let mut statement = self
            .db
            .prepare(
                "select sync_id, local, server_id, sealed_deleted from session_server_sessions
                 where scope = ?1 and owner = ?2",
            )
            .map_err(sql)?;
        let rows = statement
            .query_map(params![identity.scope, identity.user], |row| {
                Ok(Kept {
                    sync_id: row.get(0)?,
                    local: row.get(1)?,
                    server_id: row.get(2)?,
                    sealed_deleted: row.get(3)?,
                })
            })
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    /// Keeps that `sync_id` (`local`) goes to the session server, under its own id unless it has one already.
    pub(crate) fn keep_served(&self, identity: &Identity, sync_id: &str, local: &str) -> Result<()> {
        self.db
            .execute(
                "insert into session_server_sessions(scope,owner,sync_id,local,server_id) values(?1,?2,?3,?4,?3)
                 on conflict(scope,owner,sync_id) do nothing",
                params![identity.scope, identity.user, sync_id, local],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// `sync_id` goes to the session server under `server_id` from now on.
    pub(crate) fn rename_served(&self, identity: &Identity, sync_id: &str, server_id: &str) -> Result<()> {
        self.db
            .execute(
                "update session_server_sessions set server_id = ?4 where scope = ?1 and owner = ?2 and sync_id = ?3",
                params![identity.scope, identity.user, sync_id, server_id],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// The session server no longer holds `sync_id` for this computer.
    pub(crate) fn forget_served(&self, identity: &Identity, sync_id: &str) -> Result<()> {
        self.db
            .execute(
                "delete from session_server_sessions where scope = ?1 and owner = ?2 and sync_id = ?3",
                params![identity.scope, identity.user, sync_id],
            )
            .map(|_| ())
            .map_err(sql)
    }
}
