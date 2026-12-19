//! "Allow this device to control this computer?": every controller needs a yes given on this computer, for that device.
//! A trusted device without one that tries to control this computer leaves a request here, and the computer asks the
//! person. Only the person's answer here grants: no Gateway answer, directory row or trust mode writes a grant.
//!
//! A browser's grant lapses after [`BROWSER_IDLE_MS`] without use. A device that said it is a browser stays one here.

use rusqlite::{OptionalExtension, params};

use super::{Result, Store, sql};
use crate::session_sync::Identity;

pub(super) const SCHEMA: &str = "
create table if not exists code_control_grant_info (
  scope text not null, owner text not null, device_id text not null, client text, granted_at integer not null,
  primary key(scope,owner,device_id)
);
";

/// Made once: its making grandfathers the devices that already controlled this computer ([`migrate`]).
const ASKS: &str = "
create table code_control_asks (
  scope text not null, owner text not null, device_id text not null, client text,
  asked_at integer not null, declined_at integer,
  primary key(scope,owner,device_id)
);
";

/// The kind a controller says it is in its link `auth`: a browser.
pub const BROWSER: &str = "browser";
/// A browser's grant lapses after this long without a use or a link here.
pub const BROWSER_IDLE_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// A request shows this long after the device last asked.
pub const ASK_SHOWN_MS: i64 = 15 * 60 * 1000;
/// After "Don't allow", the same device does not ask again for this long.
pub const DECLINE_QUIET_MS: i64 = 24 * 60 * 60 * 1000;
/// Devices that controlled this computer within this long before the per-device grant came keep control.
const GRANDFATHER_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// A device that asks to control this computer and waits for the person's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub device_id: String,
    /// What the device said it is: [`BROWSER`], or None.
    pub client: Option<String>,
    pub asked_at: i64,
}

/// Makes `code_control_asks` once, after the control and link schemas. Before it, a computer with control not scoped
/// to granted devices let any trusted device control it. The devices that did so here within [`GRANDFATHER_MS`] keep
/// control as a grant, so nothing a person already uses stops. Every other device asks.
pub(super) fn migrate(db: &rusqlite::Connection, now: i64) -> Result<()> {
    let made: bool = db
        .query_row(
            "select count(*) from sqlite_master where type='table' and name='code_control_asks'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map_err(sql)?
        > 0;
    if made {
        return Ok(());
    }
    let since = now.saturating_sub(GRANDFATHER_MS);
    db.execute_batch("begin").map_err(sql)?;
    let done = (|| {
        db.execute_batch(ASKS)?;
        for used in [
            "select scope,owner,device_id from code_control_devices where last_used>=?1",
            "select scope,owner,device_id from link_phones where last_linked>=?1",
        ] {
            db.execute(
                &format!(
                    "insert or ignore into code_control_device_grants(scope,owner,device_id)
                     select u.scope,u.owner,u.device_id from ({used}) u
                     where not exists (select 1 from code_control_pairing_mode m
                                       where m.scope=u.scope and m.owner=u.owner and m.scoped=1)
                       and not exists (select 1 from code_control_revoked_devices r
                                       where r.scope=u.scope and r.owner=u.owner and r.device_id=u.device_id)"
                ),
                params![since],
            )?;
        }
        db.execute_batch("commit")
    })();
    done.map_err(|error| {
        if let Err(rollback) = db.execute_batch("rollback") {
            eprintln!("nexus-workbench: the control grants were not rolled back: {rollback}");
        }
        sql(error)
    })
}

impl Store {
    /// Keeps that `device_id` asked to control this computer at `now`. A device that said once it is a browser stays one.
    pub(crate) fn control_ask(
        &self,
        identity: &Identity,
        device_id: &str,
        client: Option<&str>,
        now: i64,
    ) -> Result<()> {
        self.db
            .execute(
                "insert into code_control_asks(scope,owner,device_id,client,asked_at) values(?1,?2,?3,?4,?5)
                 on conflict(scope,owner,device_id) do update set asked_at=excluded.asked_at,
                   client=case when client=?6 then client else coalesce(excluded.client,client) end",
                params![identity.scope, identity.user, device_id, client, now, BROWSER],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// The devices that wait for an answer at `now`, the newest first: each asked within [`ASK_SHOWN_MS`], has no grant,
    /// was not removed here, and was not declined within [`DECLINE_QUIET_MS`].
    pub(crate) fn control_asks(&self, identity: &Identity, now: i64) -> Result<Vec<Ask>> {
        let mut query = self
            .db
            .prepare(
                "select a.device_id,a.client,a.asked_at from code_control_asks a
                 where a.scope=?1 and a.owner=?2 and a.asked_at>=?3
                   and (a.declined_at is null or a.declined_at<?4)
                   and not exists (select 1 from code_control_device_grants g
                                   where g.scope=a.scope and g.owner=a.owner and g.device_id=a.device_id)
                   and not exists (select 1 from code_control_revoked_devices r
                                   where r.scope=a.scope and r.owner=a.owner and r.device_id=a.device_id)
                 order by a.asked_at desc",
            )
            .map_err(sql)?;
        let rows = query
            .query_map(
                params![
                    identity.scope,
                    identity.user,
                    now.saturating_sub(ASK_SHOWN_MS),
                    now.saturating_sub(DECLINE_QUIET_MS)
                ],
                |row| {
                    Ok(Ask {
                        device_id: row.get(0)?,
                        client: row.get(1)?,
                        asked_at: row.get(2)?,
                    })
                },
            )
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    /// The person said yes on this computer: `device_id` may control it, and a removal here is lifted. The switch stays
    /// as the person left it.
    pub(crate) fn control_allow(&self, identity: &Identity, device_id: &str, now: i64) -> Result<()> {
        let client = self.control_client(identity, device_id)?;
        self.control_regrant(identity, device_id)?;
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        tx.execute(
            "insert into code_control_grant_info(scope,owner,device_id,client,granted_at) values(?1,?2,?3,?4,?5)
             on conflict(scope,owner,device_id) do update set granted_at=excluded.granted_at,
               client=coalesce(excluded.client,client)",
            params![identity.scope, identity.user, device_id, client, now],
        )
        .map_err(sql)?;
        tx.execute(
            "delete from code_control_asks where scope=?1 and owner=?2 and device_id=?3",
            params![identity.scope, identity.user, device_id],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)
    }

    /// The person said "Don't allow": the device does not ask again for [`DECLINE_QUIET_MS`].
    pub(crate) fn control_decline(&self, identity: &Identity, device_id: &str, now: i64) -> Result<()> {
        self.db
            .execute(
                "update code_control_asks set declined_at=?4 where scope=?1 and owner=?2 and device_id=?3",
                params![identity.scope, identity.user, device_id, now],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// Keeps what a granted `device_id` says it is now. A device that said once it is a browser stays one. A device with
    /// no grant keeps it with its request instead ([`Store::control_ask`]).
    pub(crate) fn control_note_client(&self, identity: &Identity, device_id: &str, client: Option<&str>) -> Result<()> {
        self.db
            .execute(
                "insert into code_control_grant_info(scope,owner,device_id,client,granted_at)
                 select ?1,?2,?3,?4,0 where exists (select 1 from code_control_device_grants
                                                    where scope=?1 and owner=?2 and device_id=?3)
                 on conflict(scope,owner,device_id) do update set
                   client=case when client=?5 then client else coalesce(excluded.client,client) end",
                params![identity.scope, identity.user, device_id, client, BROWSER],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// What `device_id` said it is here, from its grant or its request: [`BROWSER`], or None.
    pub(crate) fn control_client(&self, identity: &Identity, device_id: &str) -> Result<Option<String>> {
        self.db
            .query_row(
                "select max(client) from (
                   select client from code_control_grant_info where scope=?1 and owner=?2 and device_id=?3
                   union all
                   select client from code_control_asks where scope=?1 and owner=?2 and device_id=?3)",
                params![identity.scope, identity.user, device_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(sql)
    }

    /// Whether `device_id`'s grant lapsed at `now`: it is a browser's, and neither granted, used nor linked here within
    /// [`BROWSER_IDLE_MS`].
    pub(crate) fn control_grant_lapsed(&self, identity: &Identity, device_id: &str, now: i64) -> Result<bool> {
        Ok(self
            .control_grant_lapses_at(identity, device_id)?
            .is_some_and(|lapses_at| now >= lapses_at))
    }

    /// When `device_id`'s grant lapses unless it is used or linked again: [`BROWSER_IDLE_MS`] after a browser was last
    /// granted, used or linked here. None: it does not lapse.
    pub(crate) fn control_grant_lapses_at(&self, identity: &Identity, device_id: &str) -> Result<Option<i64>> {
        if self.control_client(identity, device_id)?.as_deref() != Some(BROWSER) {
            return Ok(None);
        }
        let last: i64 = self
            .db
            .query_row(
                "select max(coalesce((select granted_at from code_control_grant_info
                                      where scope=?1 and owner=?2 and device_id=?3),0),
                            coalesce((select last_used from code_control_devices
                                      where scope=?1 and owner=?2 and device_id=?3),0),
                            coalesce((select last_linked from link_phones
                                      where scope=?1 and owner=?2 and device_id=?3),0))",
                params![identity.scope, identity.user, device_id],
                |row| row.get(0),
            )
            .map_err(sql)?;
        Ok(Some(last.saturating_add(BROWSER_IDLE_MS)))
    }
}

#[cfg(test)]
#[path = "control_asks_tests.rs"]
mod tests;
