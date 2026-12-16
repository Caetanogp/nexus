//! The device link's local records: the phones linked here and when (for "last seen" and "Controlled from"), and the
//! direct listener's port. No content.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, params};

use super::{Result, Store, sql};
use crate::session_sync::{FailureKind, Identity, PrivateThread, RawEvent, Target};

pub(super) const SCHEMA: &str = "
create table if not exists link_phones (
  scope text not null, owner text not null, device_id text not null, last_linked integer not null,
  primary key(scope,owner,device_id)
);
create table if not exists link_settings (key text primary key, value text not null);
";

fn db<T>(result: rusqlite::Result<T>) -> std::result::Result<T, FailureKind> {
    result.map_err(|_| FailureKind::LocalStore)
}

/// At most this many phones are kept per account: the most recently linked.
const PHONES: i64 = 64;

impl Store {
    /// Keeps that `device_id` was linked here at `at`.
    pub(crate) fn link_phone_seen(&self, identity: &Identity, device_id: &str, at: i64) -> Result<()> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        tx.execute(
            "insert into link_phones(scope,owner,device_id,last_linked) values(?1,?2,?3,?4)
             on conflict(scope,owner,device_id) do update set last_linked=max(last_linked,excluded.last_linked)",
            params![identity.scope, identity.user, device_id, at],
        )
        .map_err(sql)?;
        tx.execute(
            "delete from link_phones where scope=?1 and owner=?2 and device_id not in
               (select device_id from link_phones where scope=?1 and owner=?2 order by last_linked desc limit ?3)",
            params![identity.scope, identity.user, PHONES],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)
    }

    /// When each phone was last linked here for `identity`.
    pub(crate) fn link_phones(&self, identity: &Identity) -> Result<HashMap<String, i64>> {
        let mut query = self
            .db
            .prepare("select device_id,last_linked from link_phones where scope=?1 and owner=?2")
            .map_err(sql)?;
        let rows = query
            .query_map(params![identity.scope, identity.user], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    pub(crate) fn link_setting(&self, key: &str) -> Result<Option<String>> {
        self.db
            .query_row("select value from link_settings where key=?1", [key], |row| row.get(0))
            .optional()
            .map_err(sql)
    }

    pub(crate) fn set_link_setting(&self, key: &str, value: &str) -> Result<()> {
        self.db
            .execute(
                "insert into link_settings(key,value) values(?1,?2) on conflict(key) do update set value=excluded.value",
                params![key, value],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// The events of `target` after local event `after`, at most `limit`, with the thread's private metadata, as the
    /// upload seals them. An event too large to seal is skipped, as it is never uploaded either.
    pub(crate) fn link_events(
        &self,
        target: &Target,
        after: i64,
        limit: usize,
    ) -> std::result::Result<(PrivateThread, Vec<RawEvent>), FailureKind> {
        let (title, name, path): (String, String, String) = db(self.db.query_row(
            "select t.title, coalesce(p.name, ''), coalesce(p.path, '')
             from known_threads t left join projects p on p.id = t.project_id where t.id = ?1 and t.scope = ?2",
            params![target.local, target.identity.scope],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ))?;
        let mut statement = db(self.db.prepare(
            "select seq, at, case when length(cast(body as blob)) <= ?3 then body else null end
             from events where thread_id = ?1 and seq > ?2 order by seq limit ?4",
        ))?;
        let rows = db(statement.query_map(
            params![
                target.local,
                after,
                crate::session_sync::MAX_PLAINTEXT as i64,
                limit as i64
            ],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        ))?;
        let mut events = Vec::new();
        for row in rows {
            let (seq, at, body) = db(row)?;
            if let Some(body) = body {
                events.push(RawEvent { seq, at, body });
            }
        }
        Ok((
            PrivateThread {
                origin: self.computer_origin(&target.identity.scope, &target.identity.user).ok(),
                local_id: target.local.clone(),
                title,
                project_name: name,
                project_path: path,
            },
            events,
        ))
    }

    /// The highest local event number of `thread`, 0 for none.
    pub(crate) fn link_last_seq(&self, thread: &str) -> Result<i64> {
        self.db
            .query_row(
                "select coalesce(max(seq), 0) from events where thread_id = ?1",
                [thread],
                |row| row.get(0),
            )
            .map_err(sql)
    }

    /// The receipt of command `id` for `identity`: None when there is none, Some(None) while its outcome is uncertain.
    pub(crate) fn control_receipt(&self, identity: &Identity, id: &str) -> Result<Option<Option<bool>>> {
        self.db
            .query_row(
                "select completed from code_control_receipts where command_id=?1 and scope=?2 and owner=?3",
                params![id, identity.scope, identity.user],
                |row| row.get::<_, Option<bool>>(0),
            )
            .optional()
            .map_err(sql)
    }

    /// The stored target of computer request `id`, when this computer reserved it.
    pub(crate) fn computer_request(
        &self,
        scope: &str,
        owner: &str,
        id: &str,
    ) -> Result<Option<crate::computer::RequestTarget>> {
        let target: Option<String> = self
            .db
            .query_row(
                "select target from computer_requests where id=?1 and scope=?2 and owner=?3",
                params![id, scope, owner],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)?;
        target
            .map(|target| serde_json::from_str(&target).map_err(sql))
            .transpose()
    }

    /// The store's file, when it has one.
    pub fn file(&self) -> Option<std::path::PathBuf> {
        match self.target.as_ref() {
            super::Target::File(path) => Some(path.clone()),
            _ => None,
        }
    }
}
