//! Local opt-in, fair polling and command receipts. Receipts contain no message or approval content. Who controls this
//! computer: each verified device's last use here, and each thread's last sender, with no content either.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, params};

use super::{Result, Store, sql};
use crate::session_sync::{DeviceTrust, Identity, Target};

pub(super) const SCHEMA: &str = "
create table if not exists code_control_settings (
  scope text not null, owner text not null, enabled integer not null check (enabled in (0,1)), heartbeat integer not null default 0,
  primary key(scope,owner)
);
create table if not exists code_control_pairing_mode (
  scope text not null, owner text not null, scoped integer not null check (scoped in (0,1)),
  primary key(scope,owner)
);
create table if not exists code_control_device_grants (
  scope text not null, owner text not null, device_id text not null,
  primary key(scope,owner,device_id)
);
create table if not exists code_control_revoked_devices (
  scope text not null, owner text not null, device_id text not null,
  primary key(scope,owner,device_id)
);
create table if not exists code_control_poll (
  thread_id text primary key, last_poll integer not null, last_lease integer not null default 0
);
create table if not exists code_control_gone (
  sync_id text primary key, at integer not null
);
create table if not exists code_control_receipts (
  command_id text primary key, scope text not null, owner text not null, sync_id text not null,
  completed integer check (completed in (0,1)),
  acknowledged integer not null default 0 check (acknowledged in (0,1))
);
create table if not exists code_control_devices (
  scope text not null, owner text not null, device_id text not null, last_used integer not null,
  primary key(scope,owner,device_id)
);
create table if not exists code_control_thread_senders (
  thread_id text primary key, scope text not null, owner text not null, device_id text not null, at integer not null
);
";

/// At most this many devices' last use is kept per account: the most recent.
const USED_DEVICES: i64 = 64;
/// A thread's last sender is kept this long. The session shows it for far less
/// ([`crate::session_sync::control::CONTROLLED_RECENTLY_MS`]).
const THREAD_SENDER_KEPT_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// The person's own Remote control choice on this computer. `code_control_settings` cannot tell it apart from no
/// choice: a lease writes a row that is off. Under Gateway's device trust, no row here means on.
const CHOICES: &str = "
create table code_control_choices (
  scope text not null, owner text not null, enabled integer not null check (enabled in (0,1)),
  primary key(scope,owner)
);
";

/// Makes `code_control_choices` once, after [`SCHEMA`]. A file from before it keeps every stored switch as a choice, off
/// included. No column proves who wrote an off: a lease writes `enabled=0` and a heartbeat whether control is on or off,
/// and the next lease after the person's off overwrites its `heartbeat=0`. So an old off stays off, and only a person
/// with no row at all gets Gateway's default.
pub(super) fn migrate(db: &rusqlite::Connection) -> Result<()> {
    let made: bool = db
        .query_row(
            "select count(*) from sqlite_master where type='table' and name='code_control_choices'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map_err(sql)?
        > 0;
    if made {
        return Ok(());
    }
    db.execute_batch(&format!(
        "begin; {CHOICES}
         insert into code_control_choices(scope,owner,enabled)
           select scope,owner,enabled from code_control_settings;
         commit;"
    ))
    .map_err(|error| {
        if let Err(rollback) = db.execute_batch("rollback") {
            eprintln!("nexus-workbench: the Remote control choices were not rolled back: {rollback}");
        }
        sql(error)
    })
}

fn set_enabled_in(tx: &rusqlite::Transaction<'_>, scope: &str, owner: &str, enabled: bool) -> Result<()> {
    let previous: bool = tx
        .query_row(
            "select enabled from code_control_settings where scope=?1 and owner=?2",
            params![scope, owner],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql)?
        .unwrap_or(false);
    if previous != enabled {
        tx.execute(
            "insert into computer_generations(scope,owner,generation,enabled) values(?1,?2,1,?3)
             on conflict(scope,owner) do update set generation=computer_generations.generation+1,enabled=excluded.enabled",
            params![scope, owner, enabled],
        ).map_err(sql)?;
    }
    tx.execute(
        "insert into code_control_settings(scope,owner,enabled) values (?1,?2,?3)
         on conflict(scope,owner) do update set enabled=excluded.enabled,heartbeat=0",
        params![scope, owner, enabled],
    )
    .map_err(sql)?;
    tx.execute(
        "insert into code_control_choices(scope,owner,enabled) values (?1,?2,?3)
         on conflict(scope,owner) do update set enabled=excluded.enabled",
        params![scope, owner, enabled],
    )
    .map_err(sql)?;
    tx.execute(
        "update code_control_poll set last_lease=0 where thread_id in
        (select thread_id from session_sync_threads where scope=?1 and owner=?2)",
        params![scope, owner],
    )
    .map_err(sql)?;
    Ok(())
}

impl Store {
    /// A computer joined through a connection link (`Api::computer_join_allow`): see [`Store::control_grant_in`].
    pub(crate) fn control_grant(&self, identity: &Identity, trust: DeviceTrust, device_id: &str) -> Result<()> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        self.control_grant_in(&tx, identity, trust, device_id)?;
        tx.commit().map_err(sql)
    }

    /// Grants `device_id` control and turns Remote control on, in `tx`: a computer joined through a connection link,
    /// or a phone approved through a connection code. With Remote control off under `trust`, it scopes control to the
    /// granted devices, so only `device_id` gains it. With it on, it scopes nothing: every device the switch allowed
    /// still may, and a scope the person set (`set_granted_control`) stays. A grant lifts an earlier revoke here.
    pub(crate) fn control_grant_in(
        &self,
        tx: &rusqlite::Transaction<'_>,
        identity: &Identity,
        trust: DeviceTrust,
        device_id: &str,
    ) -> Result<()> {
        let (scope, owner) = (&identity.scope, &identity.user);
        if !self.control_enabled_in(identity, trust)? {
            tx.execute(
                "insert into code_control_pairing_mode(scope,owner,scoped) values(?1,?2,1)
                 on conflict(scope,owner) do update set scoped=1",
                params![scope, owner],
            )
            .map_err(sql)?;
        }
        tx.execute(
            "insert into code_control_device_grants(scope,owner,device_id) values(?1,?2,?3)
             on conflict(scope,owner,device_id) do nothing",
            params![scope, owner, device_id],
        )
        .map_err(sql)?;
        tx.execute(
            "delete from code_control_revoked_devices where scope=?1 and owner=?2 and device_id=?3",
            params![scope, owner, device_id],
        )
        .map_err(sql)?;
        set_enabled_in(tx, scope, owner, true)
    }

    #[cfg(test)]
    pub(crate) fn control_allows(&self, identity: &Identity, device_id: &str) -> Result<bool> {
        self.control_allows_in(identity, DeviceTrust::Approvals, device_id)
    }

    pub(crate) fn control_enabled(&self, identity: &Identity) -> Result<bool> {
        self.db
            .query_row(
                "select enabled from code_control_settings where scope=?1 and owner=?2",
                params![identity.scope, identity.user],
                |row| row.get(0),
            )
            .optional()
            .map(|enabled| enabled.unwrap_or(false))
            .map_err(sql)
    }

    /// Whether Remote control is on here under `trust`. Under approvals, the stored switch: off until the person turns
    /// it on. Under Gateway's trust, the person's own choice on this computer: off until the person turns it on.
    pub(crate) fn control_enabled_in(&self, identity: &Identity, trust: DeviceTrust) -> Result<bool> {
        match trust {
            DeviceTrust::Approvals => self.control_enabled(identity),
            DeviceTrust::Gateway => Ok(self.control_choice(identity)?.unwrap_or(false)),
        }
    }

    /// Whether `device_id` may control this computer under `trust`: Remote control is on, the device was not revoked
    /// here, and it was granted if control is scoped. The backend opens a command only from one of the person's trusted
    /// devices, so unscoped, any of them may.
    pub(crate) fn control_allows_in(&self, identity: &Identity, trust: DeviceTrust, device_id: &str) -> Result<bool> {
        if !self.control_enabled_in(identity, trust)? {
            return Ok(false);
        }
        self.db
            .query_row(
                "select (not exists (select 1 from code_control_pairing_mode where scope=?1 and owner=?2 and scoped=1)
                  or exists (select 1 from code_control_device_grants where scope=?1 and owner=?2 and device_id=?3))
                and not exists (select 1 from code_control_revoked_devices where scope=?1 and owner=?2 and device_id=?3)",
                params![identity.scope, identity.user, device_id],
                |r| r.get(0),
            )
            .map_err(sql)
    }

    /// The person's own choice on this computer, if they made one.
    fn control_choice(&self, identity: &Identity) -> Result<Option<bool>> {
        self.db
            .query_row(
                "select enabled from code_control_choices where scope=?1 and owner=?2",
                params![identity.scope, identity.user],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)
    }

    /// Remote control for `nexus devices serve`: under approvals, scoped to the granted devices, so only a device in
    /// `code_control_device_grants` may control this computer. Under Gateway's trust, unscoped: any of the person's
    /// trusted devices may, except one revoked here.
    pub(crate) fn set_granted_control(&self, identity: &Identity, trust: DeviceTrust, enabled: bool) -> Result<()> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        tx.execute(
            "insert into code_control_pairing_mode(scope,owner,scoped) values(?1,?2,?3)
             on conflict(scope,owner) do update set scoped=excluded.scoped",
            params![identity.scope, identity.user, trust == DeviceTrust::Approvals],
        )
        .map_err(sql)?;
        if self.control_enabled(identity)? != enabled || self.control_choice(identity)? != Some(enabled) {
            set_enabled_in(&tx, &identity.scope, &identity.user, enabled)?;
        }
        tx.commit().map_err(sql)
    }

    /// The devices granted control of this computer, oldest first.
    pub(crate) fn control_grants(&self, identity: &Identity) -> Result<Vec<String>> {
        let mut query = self
            .db
            .prepare("select device_id from code_control_device_grants where scope=?1 and owner=?2 order by rowid")
            .map_err(sql)?;
        let rows = query
            .query_map(params![identity.scope, identity.user], |row| row.get(0))
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    /// Takes `device_id`'s grant back and revokes it here, in either trust: it may no longer control this computer until
    /// it is granted again. Answers whether it had a grant.
    pub(crate) fn control_revoke(&self, identity: &Identity, device_id: &str) -> Result<bool> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        let removed = tx
            .execute(
                "delete from code_control_device_grants where scope=?1 and owner=?2 and device_id=?3",
                params![identity.scope, identity.user, device_id],
            )
            .map_err(sql)?
            > 0;
        tx.execute(
            "insert into code_control_revoked_devices(scope,owner,device_id) values(?1,?2,?3)
             on conflict(scope,owner,device_id) do nothing",
            params![identity.scope, identity.user, device_id],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
        Ok(removed)
    }

    /// Grants `device_id` control here again and lifts a revoke here, without touching the switch: `nexus devices phone
    /// grant` under Gateway's trust. Remote control stays as the person left it.
    pub(crate) fn control_regrant(&self, identity: &Identity, device_id: &str) -> Result<()> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        tx.execute(
            "insert into code_control_device_grants(scope,owner,device_id) values(?1,?2,?3)
             on conflict(scope,owner,device_id) do nothing",
            params![identity.scope, identity.user, device_id],
        )
        .map_err(sql)?;
        tx.execute(
            "delete from code_control_revoked_devices where scope=?1 and owner=?2 and device_id=?3",
            params![identity.scope, identity.user, device_id],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)
    }

    /// The devices revoked on this computer, oldest first.
    pub(crate) fn control_revoked(&self, identity: &Identity) -> Result<Vec<String>> {
        let mut query = self
            .db
            .prepare("select device_id from code_control_revoked_devices where scope=?1 and owner=?2 order by rowid")
            .map_err(sql)?;
        let rows = query
            .query_map(params![identity.scope, identity.user], |row| row.get(0))
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    /// Whether control is scoped to the granted devices ([`Self::control_allows_in`]).
    pub(crate) fn control_scoped(&self, identity: &Identity) -> Result<bool> {
        self.db
            .query_row(
                "select exists (select 1 from code_control_pairing_mode where scope=?1 and owner=?2 and scoped=1)",
                params![identity.scope, identity.user],
                |row| row.get(0),
            )
            .map_err(sql)
    }

    /// Calls `changed` after each write to a table the desktop's consent snapshot reads (`consent_snapshot.rs`), made
    /// through this connection. SQLite tells a connection only of its own writes: a write through another connection
    /// reaches the snapshot at its next timed refresh. None stops it.
    pub(crate) fn watch_consent(&mut self, changed: Option<Box<dyn Fn() + Send>>) -> Result<()> {
        const READ: &[&str] = &[
            "code_control_settings",
            "code_control_choices",
            "code_control_pairing_mode",
            "code_control_device_grants",
            "code_control_revoked_devices",
            "computer_generations",
            "computer_identity",
            "projects",
            "project_defaults",
            "project_claude_trust",
        ];
        let hook = changed.map(|changed| {
            move |_: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
                if READ.contains(&table) {
                    changed();
                }
            }
        });
        self.db.update_hook(hook).map_err(sql)
    }

    pub(crate) fn set_control_enabled(&self, identity: &Identity, enabled: bool) -> Result<()> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        if enabled {
            tx.execute(
                "update code_control_pairing_mode set scoped=0 where scope=?1 and owner=?2",
                params![identity.scope, identity.user],
            )
            .map_err(sql)?;
        }
        set_enabled_in(&tx, &identity.scope, &identity.user, enabled)?;
        tx.commit().map_err(sql)
    }

    /// Poll idle and completed threads too. Bound each pass and rotate the oldest poll first. A thread Gateway no
    /// longer has ([`Store::control_gone`]) is never a target again.
    pub(crate) fn control_targets(&self, identity: &Identity) -> Result<Vec<Target>> {
        let mut statement = self
            .db
            .prepare(
                "select s.thread_id from eligible_bindings s join threads t on t.id=s.thread_id
             left join code_control_poll p on p.thread_id=s.thread_id
             where s.scope=?1 and s.owner=?2 and t.scope=s.scope and s.confirmed>0
               and s.sync_id not in (select sync_id from code_control_gone)
             order by (coalesce(p.last_lease,0)>0),coalesce(p.last_poll,0),s.sync_id limit 4",
            )
            .map_err(sql)?;
        let ids = statement
            .query_map(params![identity.scope, identity.user], |row| row.get::<_, String>(0))
            .map_err(sql)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sql)?;
        ids.into_iter()
            .filter_map(|id| self.sync_target(&id).transpose())
            .collect()
    }

    pub(crate) fn control_touch(&self, target: &Target) -> Result<()> {
        self.db.execute(
            "insert into code_control_poll(thread_id,last_poll) values (?1,?2) on conflict(thread_id) do update set last_poll=excluded.last_poll",
            params![target.local,crate::now_ms()],
        ).map(|_|()).map_err(sql)
    }

    /// Gateway answered that it no longer has `target`'s thread (410, `session_sync::THREAD_GONE`): its lease is never
    /// sent again. A deletion is final, so nothing clears the mark. It names Gateway's thread, not the local one.
    pub(crate) fn control_gone(&self, target: &Target) -> Result<()> {
        self.db
            .execute(
                "insert into code_control_gone(sync_id,at) values (?1,?2) on conflict(sync_id) do nothing",
                params![target.sync_id, crate::now_ms()],
            )
            .map(|_| ())
            .map_err(sql)
    }

    pub(crate) fn control_unbound(&self, target: &Target) -> Result<bool> {
        self.db
            .query_row(
                "select last_lease=0 from code_control_poll where thread_id=?1",
                [&target.local],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)
            // nosemgrep: rust-permissive-default -- a thread that never polled holds no lease; this grants nothing
            .map(|value| value.unwrap_or(true))
    }

    pub(crate) fn control_heartbeat_due(&self, identity: &Identity) -> Result<bool> {
        let last: i64 = self
            .db
            .query_row(
                "select heartbeat from code_control_settings where scope=?1 and owner=?2",
                params![identity.scope, identity.user],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)?
            .unwrap_or(0);
        Ok(crate::now_ms().saturating_sub(last) >= 15_000)
    }

    pub(crate) fn control_leased(&self, target: &Target) -> Result<()> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        tx.execute(
            "update code_control_poll set last_lease=?2 where thread_id=?1",
            params![target.local, crate::now_ms()],
        )
        .map_err(sql)?;
        tx.execute(
            "insert into code_control_settings(scope,owner,enabled,heartbeat) values (?1,?2,0,?3)
            on conflict(scope,owner) do update set heartbeat=excluded.heartbeat",
            params![target.identity.scope, target.identity.user, crate::now_ms()],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)
    }

    pub(crate) fn control_by_sync(&self, identity: &Identity, sync_id: &str) -> Result<Option<Target>> {
        let local: Option<String> = self
            .db
            .query_row(
                "select s.thread_id from eligible_bindings s
            join threads t on t.id=s.thread_id and t.scope=s.scope where s.scope=?1 and s.owner=?2 and s.sync_id=?3",
                params![identity.scope, identity.user, sync_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)?;
        match local {
            Some(local) => self.sync_target(&local),
            None => Ok(None),
        }
    }

    /// This write precedes every side effect. A restarted process cannot replay an uncertain command.
    /// By the synced thread's id, so a command for a thread this computer no longer has is reserved, then rejected.
    pub(crate) fn control_reserve(&self, identity: &Identity, sync_id: &str, id: &str) -> Result<bool> {
        self.db
            .execute(
                "insert into code_control_receipts(command_id,scope,owner,sync_id)
             values (?1,?2,?3,?4) on conflict(command_id) do nothing",
                params![id, identity.scope, identity.user, sync_id],
            )
            .map(|changed| changed == 1)
            .map_err(sql)
    }

    pub(crate) fn control_complete(&self, identity: &Identity, sync_id: &str, id: &str, completed: bool) -> Result<()> {
        self.db.execute(
            "update code_control_receipts set completed=?5 where command_id=?1 and scope=?2 and owner=?3 and sync_id=?4",
            params![id,identity.scope,identity.user,sync_id,completed],
        ).map(|_|()).map_err(sql)
    }

    /// Results not delivered yet: every thread's, or with `only` that synced thread's (a CLI run's own).
    pub(crate) fn control_results(
        &self,
        identity: &Identity,
        only: Option<&str>,
    ) -> Result<Vec<(String, String, bool)>> {
        let mut statement = self
            .db
            .prepare(
                "select sync_id,command_id,completed from code_control_receipts
            where scope=?1 and owner=?2 and acknowledged=0 and completed is not null
            and (?3 is null or sync_id=?3) limit 20",
            )
            .map_err(sql)?;
        statement
            .query_map(params![identity.scope, identity.user, only], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(sql)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql)
    }

    pub(crate) fn control_acknowledge(&self, identity: &Identity, sync_id: &str, id: &str) -> Result<()> {
        self.db.execute("update code_control_receipts set acknowledged=1 where command_id=?1 and scope=?2 and owner=?3 and sync_id=?4",
            params![id,identity.scope,identity.user,sync_id]).map(|_|()).map_err(sql)
    }

    /// Records that `device_id`, a sender this computer verified, had something run here at `at`: a command for
    /// `thread` (a workbench thread), or with none a request to this computer. Only the last use of each device and the
    /// last sender of each thread are kept, a bounded number of each.
    pub(crate) fn control_used(
        &self,
        identity: &Identity,
        device_id: &str,
        thread: Option<&str>,
        at: i64,
    ) -> Result<()> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        tx.execute(
            "insert into code_control_devices(scope,owner,device_id,last_used) values(?1,?2,?3,?4)
             on conflict(scope,owner,device_id) do update set last_used=max(last_used,excluded.last_used)",
            params![identity.scope, identity.user, device_id, at],
        )
        .map_err(sql)?;
        tx.execute(
            "delete from code_control_devices where scope=?1 and owner=?2 and device_id not in
               (select device_id from code_control_devices where scope=?1 and owner=?2
                order by last_used desc, device_id limit ?3)",
            params![identity.scope, identity.user, USED_DEVICES],
        )
        .map_err(sql)?;
        if let Some(thread) = thread {
            tx.execute(
                "insert into code_control_thread_senders(thread_id,scope,owner,device_id,at) values(?1,?2,?3,?4,?5)
                 on conflict(thread_id) do update set scope=excluded.scope,owner=excluded.owner,
                   device_id=excluded.device_id,at=excluded.at
                 where excluded.at>=code_control_thread_senders.at",
                params![thread, identity.scope, identity.user, device_id, at],
            )
            .map_err(sql)?;
            tx.execute(
                "delete from code_control_thread_senders where at<?1",
                [at.saturating_sub(THREAD_SENDER_KEPT_MS)],
            )
            .map_err(sql)?;
        }
        tx.commit().map_err(sql)
    }

    /// The device whose command this computer last ran in `thread` for `identity`, and when.
    pub(crate) fn control_thread_sender(&self, identity: &Identity, thread: &str) -> Result<Option<(String, i64)>> {
        self.db
            .query_row(
                "select device_id,at from code_control_thread_senders where thread_id=?1 and scope=?2 and owner=?3",
                params![thread, identity.scope, identity.user],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(sql)
    }

    /// When each device last had something run here for `identity`.
    pub(crate) fn control_last_used(&self, identity: &Identity) -> Result<HashMap<String, i64>> {
        let mut query = self
            .db
            .prepare("select device_id,last_used from code_control_devices where scope=?1 and owner=?2")
            .map_err(sql)?;
        let rows = query
            .query_map(params![identity.scope, identity.user], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crash_uncertain_receipt_never_replays_or_reports_a_false_failure() {
        let root = std::env::temp_dir().join(format!("nexus-control-receipts-{}", uuid::Uuid::new_v4()));
        let path = root.join("workbench.sqlite3");
        let target = Target {
            local: "local".into(),
            identity: Identity {
                scope: "gw|org".into(),
                user: "person".into(),
            },
            sync_id: uuid::Uuid::new_v4().to_string(),
            confirmed: 1,
            epoch: Some(0),
            deleted: false,
        };
        let (identity, sync_id) = (&target.identity, target.sync_id.as_str());
        let store = Store::open(&path).expect("open");
        assert!(
            store
                .control_reserve(identity, sync_id, "command")
                .expect("reserve before side effect")
        );
        drop(store);
        let store = Store::open(&path).expect("reopen after uncertain side effect");
        assert!(
            !store
                .control_reserve(identity, sync_id, "command")
                .expect("must never replay")
        );
        assert!(
            store
                .control_results(&target.identity, None)
                .expect("results")
                .is_empty(),
            "unknown completion cannot be reported as rejected"
        );
        store
            .control_complete(identity, sync_id, "command", true)
            .expect("actual result");
        assert_eq!(
            store.control_results(&target.identity, None).expect("known result"),
            [(target.sync_id.clone(), "command".into(), true)]
        );
        store
            .control_acknowledge(&target.identity, &target.sync_id, "command")
            .expect("acknowledge");
        assert!(
            store
                .control_results(&target.identity, None)
                .expect("acknowledged")
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    fn identity(scope: &str) -> Identity {
        Identity {
            scope: scope.into(),
            user: "person".into(),
        }
    }

    #[test]
    fn under_gateway_trust_remote_control_is_off_until_the_person_turns_it_on() {
        let store = Store::in_memory().expect("store");
        let who = identity("gw|org");
        let target = Target {
            local: "local".into(),
            identity: who.clone(),
            sync_id: uuid::Uuid::new_v4().to_string(),
            confirmed: 1,
            epoch: Some(0),
            deleted: false,
        };
        let enabled = |trust| store.control_enabled_in(&who, trust).expect("enabled");
        assert!(!enabled(DeviceTrust::Approvals));
        assert!(!enabled(DeviceTrust::Gateway), "Gateway's trust alone turns nothing on");
        // A lease writes the switch off: that is no choice of the person's, and it stays off.
        store.control_leased(&target).expect("leased");
        assert!(!enabled(DeviceTrust::Approvals));
        assert!(!enabled(DeviceTrust::Gateway));
        store.set_control_enabled(&who, true).expect("on");
        assert!(enabled(DeviceTrust::Approvals));
        assert!(enabled(DeviceTrust::Gateway));
        store.set_control_enabled(&who, false).expect("off");
        assert!(!enabled(DeviceTrust::Approvals));
        assert!(!enabled(DeviceTrust::Gateway));
        store.set_control_enabled(&who, true).expect("on");
        assert!(enabled(DeviceTrust::Approvals));
        assert!(enabled(DeviceTrust::Gateway));
    }

    /// Accepts `phone` through a connection code, with signed decisions (the pairing preview) or without.
    fn approve_phone(store: &Store, who: &Identity, trust: DeviceTrust, signed_decisions: bool, phone: &str) {
        let waiting = crate::computer::InvitationRecord {
            signed_decisions,
            scope: crate::computer::Scope {
                gateway: "gw".into(),
                tenant_id: "org".into(),
                person_id: "person".into(),
            },
            invite_id: format!("invite-{phone}"),
            computer_id: "computer".into(),
            inviter: "dev_desktop".into(),
            expires_at: i64::MAX,
            secret_hash: "hash".into(),
            state: "approving".into(),
            accepted: Some(phone.into()),
            accepted_encryption: None,
            accepted_signing: None,
            accepted_request: Some("request".into()),
            accepted_name: Some("Phone".into()),
        };
        store
            .phone_invitation_save(&who.scope, &who.user, &waiting)
            .expect("saved");
        let mut connected = waiting.clone();
        connected.state = "connected".into();
        assert!(
            store
                .phone_invitation_accept(&who.scope, &who.user, trust, &waiting, &connected)
                .expect("accepted")
        );
    }

    #[test]
    fn turning_remote_control_on_from_off_lets_in_only_the_devices_the_action_names() {
        type Setup = fn(&Store, &Identity);
        type Action = fn(&Store, &Identity, DeviceTrust);
        let setups: [(&str, DeviceTrust, Setup); 3] = [
            ("never on, under approvals", DeviceTrust::Approvals, |_, _| {}),
            (
                "turned off, under Gateway's trust",
                DeviceTrust::Gateway,
                |store, who| store.set_control_enabled(who, false).expect("off"),
            ),
            ("off with an unscoped mode row", DeviceTrust::Approvals, |store, who| {
                store
                    .set_granted_control(who, DeviceTrust::Gateway, false)
                    .expect("unscoped off")
            }),
        ];
        let actions: [(&str, Action, &[&str]); 5] = [
            (
                "joined through a link",
                |store, who, trust| store.control_grant(who, trust, "dev_named").expect("granted"),
                &["dev_named"],
            ),
            (
                "phone approved",
                |store, who, trust| approve_phone(store, who, trust, false, "dev_named"),
                &["dev_named"],
            ),
            (
                "phone approved in the preview",
                |store, who, trust| approve_phone(store, who, trust, true, "dev_named"),
                &["dev_named"],
            ),
            (
                "`nexus devices serve` on",
                |store, who, _| {
                    store
                        .set_granted_control(who, DeviceTrust::Approvals, true)
                        .expect("on")
                },
                &[],
            ),
            (
                "the person's switch on",
                |store, who, _| store.set_control_enabled(who, true).expect("on"),
                &["dev_named", "dev_other"],
            ),
        ];
        for (setup, trust, prepare) in setups {
            for (action, act, named) in actions {
                let store = Store::in_memory().expect("store");
                let who = identity("gw|org");
                prepare(&store, &who);
                assert!(!store.control_enabled_in(&who, trust).expect("off"), "{setup}");
                act(&store, &who, trust);
                assert!(store.control_enabled_in(&who, trust).expect("on"), "{setup}, {action}");
                for device in ["dev_named", "dev_other"] {
                    assert_eq!(
                        store.control_allows_in(&who, trust, device).expect("allows"),
                        named.contains(&device),
                        "{setup}, {action}: {device}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_revoked_device_loses_control_here_in_either_trust_until_granted_again() {
        for trust in [DeviceTrust::Approvals, DeviceTrust::Gateway] {
            let store = Store::in_memory().expect("store");
            let who = identity("gw|org");
            let allows = |device| store.control_allows_in(&who, trust, device).expect("allows");
            // On for every trusted device, and the phone approved on top.
            store.set_control_enabled(&who, true).expect("on");
            approve_phone(&store, &who, trust, true, "dev_phone");
            assert!(allows("dev_phone") && allows("dev_other"), "{trust:?}");
            assert!(
                store.control_revoke(&who, "dev_phone").expect("revoked"),
                "{trust:?}: had a grant"
            );
            assert!(!allows("dev_phone"), "{trust:?}");
            assert!(allows("dev_other"), "{trust:?}: only the revoked device loses control");
            // A device with no grant is revoked here too.
            assert!(
                !store.control_revoke(&who, "dev_other").expect("revoked"),
                "{trust:?}: no grant"
            );
            assert!(!allows("dev_other"), "{trust:?}");
            // Neither the switch nor `nexus devices serve` lets a revoked device back in.
            store.set_control_enabled(&who, false).expect("off");
            store.set_control_enabled(&who, true).expect("on");
            store.set_granted_control(&who, trust, true).expect("serve");
            assert!(!allows("dev_phone") && !allows("dev_other"), "{trust:?}");
            // A new grant does: the device joined again.
            store.control_grant(&who, trust, "dev_phone").expect("granted");
            assert!(allows("dev_phone"), "{trust:?}");
            assert!(!allows("dev_other"), "{trust:?}");
        }
    }

    #[test]
    fn a_regrant_lifts_a_revoke_here_and_leaves_the_switch_as_it_was() {
        for trust in [DeviceTrust::Approvals, DeviceTrust::Gateway] {
            let store = Store::in_memory().expect("store");
            let who = identity("gw|org");
            let allows = |device| store.control_allows_in(&who, trust, device).expect("allows");
            store.set_granted_control(&who, trust, true).expect("serve");
            store.control_revoke(&who, "dev_phone").expect("revoked");
            store.control_revoke(&who, "dev_other").expect("revoked");
            assert_eq!(
                store.control_revoked(&who).expect("revoked"),
                ["dev_phone", "dev_other"]
            );
            store.control_regrant(&who, "dev_phone").expect("regranted");
            assert!(allows("dev_phone"), "{trust:?}: granted again, under a scope too");
            assert!(!allows("dev_other"), "{trust:?}: only the named device");
            assert_eq!(store.control_revoked(&who).expect("revoked"), ["dev_other"]);
            assert_eq!(store.control_grants(&who).expect("grants"), ["dev_phone"]);
            // Off stays off: a regrant turns nothing on.
            store.set_control_enabled(&who, false).expect("off");
            store.control_regrant(&who, "dev_other").expect("regranted");
            assert!(!store.control_enabled_in(&who, trust).expect("off"), "{trust:?}");
            assert!(!allows("dev_other"), "{trust:?}");
            assert!(store.control_revoked(&who).expect("revoked").is_empty());
        }
    }

    #[test]
    fn an_approval_with_remote_control_on_scopes_nothing_and_keeps_a_chosen_scope() {
        for trust in [DeviceTrust::Approvals, DeviceTrust::Gateway] {
            let store = Store::in_memory().expect("store");
            let who = identity("gw|org");
            let allows = |device| store.control_allows_in(&who, trust, device).expect("allows");
            // Remote control on, for every trusted device, before a new phone pairs.
            store.set_control_enabled(&who, true).expect("on");
            approve_phone(&store, &who, trust, true, "dev_new_phone");
            assert!(allows("dev_new_phone") && allows("dev_trusted_phone"), "{trust:?}");
            assert_eq!(store.control_grants(&who).expect("grants"), ["dev_new_phone"]);
            // The person's off sticks; a pass reading the switch never turns it back on.
            store.set_control_enabled(&who, false).expect("off");
            assert!(!store.control_enabled_in(&who, trust).expect("off"), "{trust:?}");
        }
        // Scoped on purpose (`nexus devices serve` under approvals): an approval lets the new phone in, and no other.
        let store = Store::in_memory().expect("store");
        let who = identity("gw|org");
        store
            .set_granted_control(&who, DeviceTrust::Approvals, true)
            .expect("scoped");
        approve_phone(&store, &who, DeviceTrust::Approvals, false, "dev_phone");
        assert!(store.control_allows(&who, "dev_phone").expect("granted"));
        assert!(!store.control_allows(&who, "dev_trusted_phone").expect("still scoped"));
    }

    #[test]
    fn keeps_each_threads_last_sender_and_each_devices_last_use_per_account() {
        let store = Store::in_memory().expect("store");
        let (me, other) = (identity("gw|org"), identity("gw|other-org"));
        store
            .control_used(&me, "dev_phone", Some("thread-a"), 1_000)
            .expect("used");
        store
            .control_used(&me, "dev_tablet", Some("thread-a"), 2_000)
            .expect("used");
        // A late write of an older command never takes the thread back.
        store
            .control_used(&me, "dev_phone", Some("thread-a"), 1_500)
            .expect("used");
        // A request to the computer names no thread.
        store.control_used(&me, "dev_phone", None, 3_000).expect("used");
        assert_eq!(
            store.control_thread_sender(&me, "thread-a").expect("sender"),
            Some(("dev_tablet".to_string(), 2_000))
        );
        assert_eq!(store.control_thread_sender(&me, "thread-b").expect("none"), None);
        assert_eq!(
            store.control_thread_sender(&other, "thread-a").expect("other account"),
            None,
            "another account's session reads nothing"
        );
        let used = store.control_last_used(&me).expect("last used");
        assert_eq!(used.get("dev_phone"), Some(&3_000));
        assert_eq!(used.get("dev_tablet"), Some(&2_000));
        assert!(store.control_last_used(&other).expect("other").is_empty());
    }

    #[test]
    fn who_controlled_what_stays_bounded() {
        let store = Store::in_memory().expect("store");
        let me = identity("gw|org");
        let now = 100 * THREAD_SENDER_KEPT_MS;
        for n in 0..USED_DEVICES + 6 {
            store
                .control_used(&me, &format!("dev_{n}"), None, now + n)
                .expect("used");
        }
        let used = store.control_last_used(&me).expect("last used");
        assert_eq!(used.len() as i64, USED_DEVICES, "only the most recent devices");
        assert!(!used.contains_key("dev_0") && used.contains_key(&format!("dev_{}", USED_DEVICES + 5)));
        store
            .control_used(&me, "dev_phone", Some("old"), now - THREAD_SENDER_KEPT_MS - 1)
            .expect("old");
        store.control_used(&me, "dev_phone", Some("new"), now).expect("new");
        assert_eq!(store.control_thread_sender(&me, "old").expect("pruned"), None);
        assert!(store.control_thread_sender(&me, "new").expect("kept").is_some());
    }

    #[test]
    fn a_file_from_before_the_choices_keeps_every_off_and_only_an_untouched_computer_reads_on() {
        let root = std::env::temp_dir().join(format!("nexus-control-choices-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("folder");
        let path = root.join("workbench.sqlite3");
        {
            let old = rusqlite::Connection::open(&path).expect("old file");
            old.execute_batch(SCHEMA).expect("old schema");
            // On; the person's off (heartbeat 0); an off a later lease overwrote (heartbeat set); off after pairing.
            old.execute_batch(
                "insert into code_control_settings(scope,owner,enabled,heartbeat) values
                   ('on','person',1,0),('off','person',0,0),('leased','person',0,1767000000000),
                   ('paired','person',0,0);
                 insert into code_control_pairing_mode(scope,owner,scoped) values ('paired','person',1);",
            )
            .expect("old rows");
        }
        let store = Store::open(&path).expect("migrated");
        let enabled = |scope: &str, trust| store.control_enabled_in(&identity(scope), trust).expect("enabled");
        assert!(enabled("on", DeviceTrust::Gateway) && enabled("on", DeviceTrust::Approvals));
        for off in ["off", "leased", "paired"] {
            assert!(
                !enabled(off, DeviceTrust::Gateway),
                "{off} stays off under Gateway trust"
            );
            assert!(!enabled(off, DeviceTrust::Approvals), "{off}");
        }
        // A computer with no row at all was never touched: off until the person turns it on.
        assert!(!enabled("never", DeviceTrust::Gateway) && !enabled("never", DeviceTrust::Approvals));
        drop(store);
        // Opening it again changes no choice, and a new one sticks.
        let store = Store::open(&path).expect("reopened");
        store.set_control_enabled(&identity("leased"), true).expect("on");
        drop(store);
        let store = Store::open(&path).expect("reopened");
        let enabled = |scope: &str| {
            store
                .control_enabled_in(&identity(scope), DeviceTrust::Gateway)
                .expect("enabled")
        };
        assert!(enabled("leased") && !enabled("off") && !enabled("never"));
        let _ = std::fs::remove_dir_all(root);
    }
}
