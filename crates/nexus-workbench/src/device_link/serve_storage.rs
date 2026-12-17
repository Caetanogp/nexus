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
create table if not exists session_server_confirmed (
  scope text not null, owner text not null, sync_id text not null,
  primary key(scope,owner,sync_id)
);
create table if not exists session_server_old_copies (
  scope text not null, owner text not null, server_id text not null,
  primary key(scope,owner,server_id)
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
    /// Its sealed copy in Gateway is deleted (`device_link/serve/session.rs`, `migrate`).
    pub sealed_deleted: bool,
    /// Gateway said it holds the session: it took an `append`, or its `hello` listed it. Until then sealed sync goes on.
    pub confirmed: bool,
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
                "select s.sync_id, s.local, s.server_id, s.sealed_deleted,
                   exists(select 1 from session_server_confirmed c
                          where c.scope = s.scope and c.owner = s.owner and c.sync_id = s.sync_id)
                 from session_server_sessions s
                 where s.scope = ?1 and s.owner = ?2",
            )
            .map_err(sql)?;
        let rows = statement
            .query_map(params![identity.scope, identity.user], |row| {
                Ok(Kept {
                    sync_id: row.get(0)?,
                    local: row.get(1)?,
                    server_id: row.get(2)?,
                    sealed_deleted: row.get(3)?,
                    confirmed: row.get(4)?,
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

    /// Gateway said it holds `sync_id`: sealed sync leaves it alone from now on ([`Kept::confirmed`]).
    pub(crate) fn confirm_served(&self, identity: &Identity, sync_id: &str) -> Result<()> {
        self.db
            .execute(
                "insert or ignore into session_server_confirmed(scope,owner,sync_id) values(?1,?2,?3)",
                params![identity.scope, identity.user, sync_id],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// The session server no longer holds `sync_id` for this computer.
    pub(crate) fn forget_served(&self, identity: &Identity, sync_id: &str) -> Result<()> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        let session = params![identity.scope, identity.user, sync_id];
        tx.execute(
            "delete from session_server_sessions where scope = ?1 and owner = ?2 and sync_id = ?3",
            session,
        )
        .map_err(sql)?;
        tx.execute(
            "delete from session_server_confirmed where scope = ?1 and owner = ?2 and sync_id = ?3",
            session,
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)
    }

    /// Gateway deleted `sync_id`'s sealed copy and its key copies: the session server holds it alone.
    pub(crate) fn mark_sealed_deleted(&self, identity: &Identity, sync_id: &str) -> Result<()> {
        self.db
            .execute(
                "update session_server_sessions set sealed_deleted = 1 where scope = ?1 and owner = ?2 and sync_id = ?3",
                params![identity.scope, identity.user, sync_id],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// The session server's ids of sessions that bound again under a new id: their copies there wait for deletion.
    pub(crate) fn old_server_copies(&self, identity: &Identity) -> Result<Vec<String>> {
        let mut statement = self
            .db
            .prepare("select server_id from session_server_old_copies where scope = ?1 and owner = ?2")
            .map_err(sql)?;
        let rows = statement
            .query_map(params![identity.scope, identity.user], |row| row.get(0))
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    /// The session server no longer holds the old copy `server_id`.
    pub(crate) fn forget_old_server_copy(&self, identity: &Identity, server_id: &str) -> Result<()> {
        self.db
            .execute(
                "delete from session_server_old_copies where scope = ?1 and owner = ?2 and server_id = ?3",
                params![identity.scope, identity.user, server_id],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// Gives every session the session server held for `identity` back to sealed sync. A session whose sealed copy
    /// Gateway deleted keeps that deletion (410) under its old id, so it binds again under a new one and seals its whole
    /// history from the start; its copy on the session server waits for deletion ([`Store::old_server_copies`]).
    /// Returns how many sessions came back.
    pub(crate) fn release_served(&self, identity: &Identity) -> Result<usize> {
        let kept = self.kept(identity)?;
        if kept.is_empty() {
            return Ok(0);
        }
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        for session in kept.iter().filter(|session| session.sealed_deleted) {
            bind_again(&tx, identity, &session.local)?;
            tx.execute(
                "insert or ignore into session_server_old_copies(scope,owner,server_id) values(?1,?2,?3)",
                params![identity.scope, identity.user, session.server_id],
            )
            .map_err(sql)?;
        }
        let account = params![identity.scope, identity.user];
        tx.execute(
            "delete from session_server_sessions where scope = ?1 and owner = ?2",
            account,
        )
        .map_err(sql)?;
        tx.execute(
            "delete from session_server_confirmed where scope = ?1 and owner = ?2",
            account,
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
        Ok(kept.len())
    }

    /// Seals again every session whose sealed copy Gateway deleted, while the session server keeps serving it: the
    /// session binds again under a new sync id and seals its whole history from the start, as
    /// [`Store::release_served`] does. Its id on the session server stays. Returns how many sessions seal again.
    pub(crate) fn reseal_served(&self, identity: &Identity) -> Result<usize> {
        let deleted: Vec<Kept> = self
            .kept(identity)?
            .into_iter()
            .filter(|session| session.sealed_deleted)
            .collect();
        if deleted.is_empty() {
            return Ok(0);
        }
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        for session in &deleted {
            let sync_id = bind_again(&tx, identity, &session.local)?;
            let moved = params![identity.scope, identity.user, session.sync_id, sync_id];
            tx.execute(
                "update session_server_sessions set sync_id = ?4, sealed_deleted = 0
                 where scope = ?1 and owner = ?2 and sync_id = ?3",
                moved,
            )
            .map_err(sql)?;
            tx.execute(
                "update session_server_confirmed set sync_id = ?4 where scope = ?1 and owner = ?2 and sync_id = ?3",
                moved,
            )
            .map_err(sql)?;
        }
        tx.commit().map_err(sql)?;
        Ok(deleted.len())
    }
}

/// Binds `local` to sealed sync again under a new sync id, with nothing sealed yet. Returns the new id.
fn bind_again(tx: &rusqlite::Transaction<'_>, identity: &Identity, local: &str) -> Result<String> {
    let sync_id = uuid::Uuid::now_v7().to_string();
    tx.execute(
        "update session_sync_threads set sync_id = ?4, confirmed = 0, epoch = null, archived_synced = null,
           last_attempt = 0
         where thread_id = ?1 and scope = ?2 and owner = ?3",
        params![local, identity.scope, identity.user, sync_id],
    )
    .map_err(sql)?;
    tx.execute("delete from session_sync_outbox where thread_id = ?1", [local])
        .map_err(sql)?;
    Ok(sync_id)
}
