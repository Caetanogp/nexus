//! Local profile history stays outside the legacy thread, search and sync tables.
//!
//! Keep custom rows in `custom_threads` and `custom_events`.
//! Session reads and writes check the installation, owner and scope through [`HistoryScope`].
//! See `crates/nexus-workbench/src/local_acp/README.md` for the storage design.

use super::{Connection, Result, Store, Target, ThreadStatus, params, sql};
use crate::event::WbEvent;
use crate::local_acp::Start;
use rusqlite::types::ValueRef;
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior};
use uuid::Uuid;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) struct CustomExitEvents<'a> {
    pub(crate) dispatched: Option<&'a crate::local_acp::DispatchedApproval>,
    pub(crate) events: &'a [WbEvent],
}

pub(super) const SCHEMA: &str = "
create table if not exists custom_threads (
  id text primary key not null,
  scope text not null check(length(trim(scope))>0),
  installation blob not null check(length(installation)=16 and installation<>zeroblob(16)),
  owner blob not null check(length(owner)=16 and owner<>zeroblob(16)),
  profile text not null check(length(profile)>0),
  revision text not null check(length(revision)>0),
  native_id text check(length(native_id)>0),
  project_id text not null,
  title text not null,
  status text not null,
  run_token blob,
  created_at integer not null default 0,
  updated_at integer not null default 0,
  archived integer not null default 0,
  pinned integer not null default 0,
  name text,
  acted_at integer,
  unique(scope,installation,owner,profile,native_id)
);
create table if not exists custom_events (
  thread_id text not null,
  seq integer not null,
  at integer not null,
  body text not null,
  primary key(thread_id,seq)
);";

fn schema_state(db: &Connection) -> Result<(bool, bool, bool, bool)> {
    db.query_row(
        r#"select
            exists(select 1 from pragma_table_info('custom_threads') where name='native_id' and "notnull"),
            exists(select 1 from pragma_table_info('custom_threads') where name='run_token')
                and exists(select 1 from sqlite_schema where type='table' and name='custom_events'),
            exists(select 1 from pragma_table_info('custom_threads') where name='name'),
            exists(select 1 from pragma_table_info('custom_threads') where name='acted_at')"#,
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )
    .map_err(sql)
}

pub(super) fn initialize(db: &Connection) -> Result<()> {
    let current = (false, true, true, true);
    if schema_state(db)? == current
        && !db
            .query_row(
                "select exists(select 1 from custom_threads where created_at=0)",
                [],
                |row| row.get::<_, bool>(0),
            )
            .map_err(sql)?
    {
        return Ok(());
    }
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(sql)?;
    let state = schema_state(&tx)?;
    if state != current {
        migrate_schema(&tx, state.0)?;
    }
    // Older writers can still insert threads using the column defaults.
    backfill_timestamps(&tx)?;
    tx.commit().map_err(sql)
}

fn migrate_schema(tx: &Transaction<'_>, requires_native_id: bool) -> Result<()> {
    if requires_native_id {
        tx.execute_batch("alter table custom_threads rename to custom_threads_previous;")
            .map_err(sql)?;
    }
    tx.execute_batch(SCHEMA).map_err(sql)?;
    if requires_native_id {
        tx.execute_batch(
            "insert into custom_threads(id,scope,installation,owner,profile,revision,native_id,project_id,title,status)
             select id,scope,installation,owner,profile,revision,native_id,project_id,title,status
             from custom_threads_previous;
             drop table custom_threads_previous;",
        )
        .map_err(sql)?;
    } else {
        for (column, declaration) in [
            ("run_token", "blob"),
            ("created_at", "integer not null default 0"),
            ("updated_at", "integer not null default 0"),
            ("archived", "integer not null default 0"),
            ("pinned", "integer not null default 0"),
            ("name", "text"),
            ("acted_at", "integer"),
        ] {
            let has_column: bool = tx
                .query_row(
                    "select exists(select 1 from pragma_table_info('custom_threads') where name=?1)",
                    [column],
                    |row| row.get(0),
                )
                .map_err(sql)?;
            if !has_column {
                tx.execute_batch(&format!("alter table custom_threads add column {column} {declaration}"))
                    .map_err(sql)?;
            }
        }
    }
    tx.execute_batch(
        "create unique index if not exists custom_threads_name on custom_threads(lower(name)) where name is not null;",
    )
    .map_err(sql)
}

fn backfill_timestamps(db: &Connection) -> Result<()> {
    let mut statement = db
        .prepare(
            "select id, min(at), max(at) from custom_threads
             left join custom_events on thread_id=id and typeof(at)='integer'
             where created_at=0 group by id",
        )
        .map_err(sql)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, Option<i64>>(2)?,
            ))
        })
        .map_err(sql)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql)?;
    let mut update = db
        .prepare("update custom_threads set created_at=?2, updated_at=max(updated_at,?2,?3) where id=?1")
        .map_err(sql)?;
    for (id, first, last) in rows {
        // The session ID records creation even for a thread with no events.
        let created = Uuid::parse_str(&id)
            .ok()
            .filter(|id| id.get_version_num() == 7)
            .and_then(|id| id.get_timestamp())
            .and_then(|time| {
                let (seconds, nanos) = time.to_unix();
                i64::try_from(seconds * 1000 + u64::from(nanos / 1_000_000)).ok()
            })
            .or(first)
            .unwrap_or_default();
        update
            .execute(params![id, created, last.unwrap_or(created)])
            .map_err(sql)?;
    }
    Ok(())
}

/// Construct this from the active workbench scope and trusted local account.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct HistoryScope {
    pub(super) workbench: String,
    pub(super) installation: Uuid,
    pub(super) user: Uuid,
}

impl HistoryScope {
    pub fn new(scope: &str, installation: Uuid, user: Uuid) -> Result<Self> {
        if scope.trim().is_empty() || installation.is_nil() || user.is_nil() {
            return Err("Local history requires a scope, installation and user.".into());
        }
        Ok(Self {
            workbench: scope.into(),
            installation,
            user,
        })
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn workbench(&self) -> &str {
        &self.workbench
    }

    fn params<'a>(&'a self, id: &'a str) -> (&'a str, &'a [u8; 16], &'a [u8; 16], &'a str) {
        (
            self.workbench.as_str(),
            self.installation.as_bytes(),
            self.user.as_bytes(),
            id,
        )
    }
}

const CUSTOM_THREADS: &str = "select id,profile,revision,native_id,project_id,title,status,run_token is not null,
    created_at,updated_at,archived,pinned,name,acted_at from custom_threads where scope=?1 and installation=?2 and owner=?3";

#[derive(Debug)]
pub struct CustomThread {
    pub id: String,
    /// Keep unrecognized values readable and deletable. Validate them at the resume boundary.
    pub profile: String,
    pub revision: String,
    pub native_id: Option<String>,
    pub project_id: String,
    pub title: String,
    pub status: CustomThreadStatus,
    pub created_at: i64,
    pub updated_at: i64,
    pub archived: bool,
    pub pinned: bool,
    pub name: Option<String>,
    pub acted_at: Option<i64>,
    has_live_run: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CustomThreadStatus {
    Known(ThreadStatus),
    Unsupported(String),
}

impl CustomThreadStatus {
    fn read(value: ValueRef<'_>) -> Self {
        if let Ok(text) = value.as_str() {
            let status = ThreadStatus::parse(text);
            if status.as_str() == text {
                return Self::Known(status);
            }
        }
        Self::Unsupported(super::identity::display(value))
    }
}

fn thread(row: &Row<'_>) -> rusqlite::Result<CustomThread> {
    Ok(CustomThread {
        id: row.get(0)?,
        profile: super::identity::display(row.get_ref(1)?),
        revision: super::identity::display(row.get_ref(2)?),
        native_id: row.get_ref(3)?.as_str().ok().map(str::to_owned),
        project_id: row.get(4)?,
        title: row.get(5)?,
        status: CustomThreadStatus::read(row.get_ref(6)?),
        has_live_run: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
        archived: row.get(10)?,
        pinned: row.get(11)?,
        name: row.get(12)?,
        acted_at: row.get(13)?,
    })
}

#[derive(Debug, PartialEq)]
pub enum CustomEventBody {
    Event(Box<WbEvent>),
    /// The original event remains stored at this sequence number.
    Gap,
    /// Absent events from this entry's sequence through the last missing sequence, inclusive.
    Missing {
        through: i64,
    },
}

#[derive(Debug)]
pub struct CustomEvent {
    /// None for a stored row whose sequence cannot be decoded.
    pub seq: Option<i64>,
    pub at: Option<i64>,
    pub body: CustomEventBody,
}

pub(crate) enum RunEnd {
    FailedStart,
    ProcessExited,
    Abandoned,
}

impl Store {
    pub(crate) fn lock_custom_history(&self) -> Result<Option<crate::owner::StoreOwner>> {
        let Target::File(path) = self.target.as_ref() else {
            return Ok(None);
        };
        let mut lock = path.canonicalize().map_err(sql)?.into_os_string();
        lock.push(".custom-acp.lock");
        crate::owner::StoreOwner::take_lock(std::path::Path::new(&lock)).map(Some)
    }

    pub(crate) fn has_custom_thread(&self, id: &str) -> Result<bool> {
        self.db
            .query_row("select exists(select 1 from custom_threads where id=?1)", [id], |row| {
                row.get(0)
            })
            .map_err(sql)
    }

    pub(crate) fn has_custom_history(&self, scope: &HistoryScope) -> Result<bool> {
        self.db
            .query_row(
                "select exists(select 1 from custom_threads where scope=?1 and installation=?2 and owner=?3)",
                params![scope.workbench, scope.installation.as_bytes(), scope.user.as_bytes()],
                |row| row.get(0),
            )
            .map_err(sql)
    }

    pub(crate) fn check_custom_scope_move(&self, scope: &HistoryScope, to: &str) -> Result<()> {
        let blocked: bool = self.db.query_row(
            "select exists(select 1 from custom_threads old where old.scope=?1 and old.installation=?2 and old.owner=?3
             and (old.run_token is not null or exists(
                 select 1 from custom_threads new where new.scope=?4 and new.installation=old.installation
                 and new.owner=old.owner and new.profile=old.profile and new.native_id=old.native_id)))",
            params![scope.workbench, scope.installation.as_bytes(), scope.user.as_bytes(), to],
            |row| row.get(0),
        ).map_err(sql)?;
        if blocked {
            return Err("Local ACP history still has an active run or conflicts with the destination scope.".into());
        }
        Ok(())
    }

    pub(crate) fn move_custom_scope(&self, scope: &HistoryScope, to: &str) -> Result<usize> {
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate).map_err(sql)?;
        self.check_custom_scope_move(scope, to)?;
        let rows = tx
            .execute(
                "update custom_threads set scope=?4 where scope=?1 and installation=?2 and owner=?3",
                params![
                    scope.workbench,
                    scope.installation.as_bytes(),
                    scope.user.as_bytes(),
                    to
                ],
            )
            .map_err(sql)?;
        tx.commit().map_err(sql)?;
        Ok(rows)
    }

    pub(crate) fn insert_custom(
        &self,
        start: &Start<'_>,
        project_id: &str,
        title: &str,
        token: Uuid,
    ) -> Result<String> {
        let id = Uuid::now_v7().to_string();
        self.db.execute(
            "insert into custom_threads(id,scope,installation,owner,profile,revision,native_id,project_id,title,status,run_token,created_at,updated_at)
             values(?1,?2,?3,?4,?5,?6,null,?7,?8,'starting',?9,?10,?10)",
            params![
                id,
                start.scope.workbench,
                start.scope.installation.as_bytes(),
                start.scope.user.as_bytes(),
                start.profile.id().to_string(),
                start.profile.revision().to_string(),
                project_id,
                title,
                token.as_bytes(),
                crate::now_ms()
            ],
        )
        .map_err(sql)?;
        Ok(id)
    }

    pub(crate) fn custom_threads(&self, scope: &HistoryScope) -> Result<Vec<CustomThread>> {
        let mut stmt = self
            .db
            .prepare_cached(&format!("{CUSTOM_THREADS} order by id desc"))
            .map_err(sql)?;
        stmt.query_map(
            params![scope.workbench, scope.installation.as_bytes(), scope.user.as_bytes()],
            thread,
        )
        .map_err(sql)?
        .collect::<rusqlite::Result<_>>()
        .map_err(sql)
    }

    pub(crate) fn custom_thread(&self, scope: &HistoryScope, id: &str) -> Result<CustomThread> {
        self.db
            .prepare_cached(&format!("{CUSTOM_THREADS} and id=?4"))
            .map_err(sql)?
            .query_row(scope.params(id), thread)
            .optional()
            .map_err(sql)?
            .ok_or_else(|| "Unknown custom session.".into())
    }

    pub(crate) fn update_custom_details(
        &self,
        scope: &HistoryScope,
        id: &str,
        archived: Option<bool>,
        pinned: Option<bool>,
        name: Option<Option<&str>>,
        title: Option<&str>,
    ) -> Result<CustomThread> {
        if let Some(Some(name)) = name {
            crate::session_name::check(name)?;
        }
        let (workbench, installation, owner, id) = scope.params(id);
        self.db
            .prepare_cached(
                "update custom_threads
                 set archived=coalesce(?5,archived), pinned=coalesce(?6,pinned),
                     name=case when ?7 then ?8 else name end,
                     updated_at=case when ?5 is null and ?10 is null then updated_at else max(updated_at,?9) end,
                     title=coalesce(?10,title)
                 where scope=?1 and installation=?2 and owner=?3 and id=?4
                 returning id,profile,revision,native_id,project_id,title,status,run_token is not null,
                           created_at,updated_at,archived,pinned,name,acted_at",
            )
            .map_err(sql)?
            .query_row(
                params![
                    workbench,
                    installation,
                    owner,
                    id,
                    archived,
                    pinned,
                    name.is_some(),
                    name.flatten(),
                    crate::now_ms(),
                    title.map(str::trim).filter(|title| !title.is_empty())
                ],
                thread,
            )
            .optional()
            .map_err(|error| match error {
                rusqlite::Error::SqliteFailure(code, _)
                    if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
                {
                    "This custom session name is already taken.".into()
                }
                error => sql(error),
            })?
            .ok_or_else(|| "Unknown custom session.".into())
    }

    #[cfg(any(test, target_os = "linux", target_os = "macos"))]
    pub(crate) fn custom_thread_matching_run(
        &self,
        scope: &HistoryScope,
        id: &str,
        token: Uuid,
    ) -> Result<CustomThread> {
        let (workbench, installation, owner, id) = scope.params(id);
        self.db
            .prepare_cached(&format!("{CUSTOM_THREADS} and id=?4 and run_token=?5"))
            .map_err(sql)?
            .query_row((workbench, installation, owner, id, token.as_bytes()), thread)
            .optional()
            .map_err(sql)?
            .ok_or_else(|| "Unknown custom session.".into())
    }

    pub(crate) fn bind_custom_native(
        &self,
        scope: &HistoryScope,
        id: &str,
        token: Uuid,
        native_id: &str,
    ) -> Result<()> {
        let changed = self
            .db
            .execute(
                "update custom_threads set native_id=coalesce(native_id,?5),status='idle'
             where scope=?1 and installation=?2 and owner=?3 and id=?4 and run_token=?6
               and status='starting' and (native_id is null or native_id=?5)",
                params![
                    scope.workbench,
                    scope.installation.as_bytes(),
                    scope.user.as_bytes(),
                    id,
                    native_id,
                    token.as_bytes()
                ],
            )
            .map_err(sql)?;
        if changed != 1 {
            return Err("This custom start is no longer pending.".into());
        }
        Ok(())
    }

    /// Call after the local runner has exclusive ownership of recovery for this account.
    /// Release abandoned run tokens and interrupt busy sessions. Pending approvals remain in history.
    pub(crate) fn recover_custom(&self, scope: &HistoryScope) -> Result<()> {
        self.db
            .execute(
                "update custom_threads set run_token=null,
                 status=case when status in ('starting','running','approval') then 'interrupted' else status end
             where scope=?1 and installation=?2 and owner=?3
               and (run_token is not null or status in ('starting','running','approval'))",
                params![scope.workbench, scope.installation.as_bytes(), scope.user.as_bytes()],
            )
            .map_err(sql)?;
        Ok(())
    }

    /// Commit the normalized event and its resulting status together.
    pub(crate) fn append_custom(
        &self,
        scope: &HistoryScope,
        id: &str,
        token: Uuid,
        at: i64,
        body: &WbEvent,
        status: ThreadStatus,
    ) -> Result<i64> {
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate).map_err(sql)?;
        if !matches!(
            self.custom_run_status(scope, id, token)?,
            CustomThreadStatus::Known(status) if status != ThreadStatus::Interrupted
        ) {
            return Err("This custom run was interrupted.".into());
        }
        let seq = insert_custom_event(&tx, id, at, body)?;
        // Only a launch claim can enter startup. Record early events while awaiting native readiness.
        tx.execute(
            "update custom_threads set status=?2 where id=?1 and status<>'starting' and ?2<>'starting'",
            params![id, status.as_str()],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
        Ok(seq)
    }

    pub(crate) fn custom_send_recorded(&self, scope: &HistoryScope, id: &str, at: i64) -> Result<()> {
        let (scope, installation, owner, id) = scope.params(id);
        let changed = self
            .db
            .execute(
                "update custom_threads set acted_at=max(coalesce(acted_at,?5),?5),
                updated_at=case when archived then max(updated_at,?5) else updated_at end, archived=0
             where scope=?1 and installation=?2 and owner=?3 and id=?4",
                params![scope, installation, owner, id, at],
            )
            .map_err(sql)?;
        (changed == 1)
            .then_some(())
            .ok_or_else(|| "Unknown custom session.".into())
    }

    pub(crate) fn custom_has_events_after(&self, scope: &HistoryScope, id: &str, after: i64) -> Result<bool> {
        let (scope, installation, owner, id) = scope.params(id);
        self.db
            .query_row(
                "select exists(select 1 from custom_events where thread_id=?4 and seq>?5)
             from custom_threads where scope=?1 and installation=?2 and owner=?3 and id=?4",
                params![scope, installation, owner, id, after],
                |row| row.get(0),
            )
            .map_err(sql)
    }

    pub(crate) fn custom_events(&self, scope: &HistoryScope, id: &str) -> Result<Vec<CustomEvent>> {
        self.read_custom_events(scope, id, None)
    }

    pub(crate) fn latest_custom_events(
        &self,
        scope: &HistoryScope,
        id: &str,
        limit: usize,
    ) -> Result<Vec<CustomEvent>> {
        self.read_custom_events(scope, id, Some(limit))
    }

    fn read_custom_events(&self, scope: &HistoryScope, id: &str, limit: Option<usize>) -> Result<Vec<CustomEvent>> {
        let mut stmt = self
            .db
            .prepare(if limit.is_some() {
                "select e.seq,e.at,e.body from custom_threads t
             left join (select seq,at,body from custom_events where thread_id=?4 order by seq desc limit ?5) e on true
             where t.scope=?1 and t.installation=?2 and t.owner=?3 and t.id=?4 order by e.seq"
            } else {
                "select e.seq,e.at,e.body from custom_threads t left join custom_events e on e.thread_id=t.id
             where t.scope=?1 and t.installation=?2 and t.owner=?3 and t.id=?4 order by e.seq"
            })
            .map_err(sql)?;
        let (workbench, installation, owner, thread) = scope.params(id);
        let mut rows = match limit {
            Some(limit) => stmt.query((
                workbench,
                installation,
                owner,
                thread,
                limit.min(i64::MAX as usize) as i64,
            )),
            None => stmt.query((workbench, installation, owner, thread)),
        }
        .map_err(sql)?;
        let Some(first) = rows.next().map_err(sql)? else {
            return Err("Unknown custom session.".into());
        };
        if first.get_ref(0).map_err(sql)? == ValueRef::Null {
            return Ok(Vec::new());
        }
        let mut events = Vec::new();
        // A bounded read starts inside the history. Its first row does not imply a gap.
        let mut previous = limit.is_none().then_some(0);
        push_custom_event(&mut events, &mut previous, first)?;
        while let Some(row) = rows.next().map_err(sql)? {
            push_custom_event(&mut events, &mut previous, row)?;
        }
        Ok(events)
    }

    pub(crate) fn claim_custom_resume<T>(
        &self,
        scope: &HistoryScope,
        id: &str,
        token: Uuid,
        approve: impl FnOnce(CustomThread) -> Result<T>,
    ) -> Result<T> {
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate).map_err(sql)?;
        let thread = self.custom_thread(scope, id)?;
        let CustomThreadStatus::Known(status) = thread.status else {
            return Err("This custom session has an unknown status.".into());
        };
        if status.busy() || thread.has_live_run {
            return Err("Stop this custom session before resuming it.".into());
        }
        if self
            .custom_events(scope, id)?
            .iter()
            .any(|event| !matches!(event.body, CustomEventBody::Event(_)))
        {
            return Err("This session has a gap in its history. Start a new session.".into());
        }
        let start = approve(thread)?;
        let changed = tx
            .execute(
                "update custom_threads set status='starting',run_token=?5
             where scope=?1 and installation=?2 and owner=?3 and id=?4 and status=?6 and run_token is null",
                params![
                    scope.workbench,
                    scope.installation.as_bytes(),
                    scope.user.as_bytes(),
                    id,
                    token.as_bytes(),
                    status.as_str()
                ],
            )
            .map_err(sql)?;
        if changed != 1 {
            return Err("This custom session changed before resume.".into());
        }
        tx.commit().map_err(sql)?;
        Ok(start)
    }

    fn custom_run_status(&self, scope: &HistoryScope, id: &str, token: Uuid) -> Result<CustomThreadStatus> {
        self.db.query_row(
            "select status from custom_threads where scope=?1 and installation=?2 and owner=?3 and id=?4 and run_token=?5",
            params![scope.workbench, scope.installation.as_bytes(), scope.user.as_bytes(), id, token.as_bytes()],
            |row| Ok(CustomThreadStatus::read(row.get_ref(0)?)),
        ).optional().map_err(sql)?.ok_or_else(|| "This custom run is no longer active.".into())
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn finish_custom_with_events(
        &self,
        scope: &HistoryScope,
        id: &str,
        token: Uuid,
        end: RunEnd,
        at: i64,
        exit: CustomExitEvents<'_>,
    ) -> Result<Vec<i64>> {
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate).map_err(sql)?;
        // Match the original claim before touching its events. The transaction releases the
        // claim and saves the interruption together, even when the Desktop account changed.
        end_custom_run(&tx, scope, id, token, end)?;
        let mut sequences = Vec::with_capacity(exit.events.len() + usize::from(exit.dispatched.is_some()));
        if let Some(dispatched) = exit.dispatched {
            sequences.push(insert_custom_event(&tx, id, at, &dispatched.event())?);
        }
        for event in exit.events {
            if !matches!(
                event,
                WbEvent::Text { .. }
                    | WbEvent::Thinking { .. }
                    | WbEvent::Error { .. }
                    | WbEvent::ApprovalResolved {
                        decision: crate::event::Decision::Expired,
                        ..
                    }
                    | WbEvent::TurnEnd {
                        status: crate::event::TurnStatus::Interrupted,
                        cost_usd: None,
                        ..
                    }
            ) {
                return Err("Invalid local ACP shutdown event.".into());
            }
            sequences.push(insert_custom_event(&tx, id, at, event)?);
        }
        tx.commit().map_err(sql)?;
        Ok(sequences)
    }

    pub(crate) fn end_custom_run(&self, scope: &HistoryScope, id: &str, token: Uuid, end: RunEnd) -> Result<()> {
        end_custom_run(&self.db, scope, id, token, end)
    }

    pub(crate) fn delete_custom(&self, scope: &HistoryScope, id: &str) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate).map_err(sql)?;
        let (status, has_live_run) = tx
            .query_row(
                "select status,run_token is not null from custom_threads where scope=?1 and installation=?2 and owner=?3 and id=?4",
                scope.params(id),
                |row| Ok((CustomThreadStatus::read(row.get_ref(0)?), row.get::<_, bool>(1)?)),
            )
            .optional()
            .map_err(sql)?
            .ok_or("Unknown custom session.")?;
        if has_live_run || matches!(status, CustomThreadStatus::Known(status) if status.busy()) {
            return Err("Stop this custom session before deleting its history.".into());
        }
        tx.execute("delete from custom_events where thread_id=?1", [id])
            .map_err(sql)?;
        tx.execute("delete from custom_threads where id=?1", [id])
            .map_err(sql)?;
        tx.commit().map_err(sql)
    }
}

fn end_custom_run(db: &Connection, scope: &HistoryScope, id: &str, token: Uuid, end: RunEnd) -> Result<()> {
    let pending_only = matches!(end, RunEnd::FailedStart);
    let changed = db
        .execute(
            "update custom_threads set run_token=null,
                 status=case when status in ('starting','running','approval') then 'interrupted' else status end
             where scope=?1 and installation=?2 and owner=?3 and id=?4 and run_token=?5
               and (not ?6 or status='starting')",
            params![
                scope.workbench,
                scope.installation.as_bytes(),
                scope.user.as_bytes(),
                id,
                token.as_bytes(),
                pending_only
            ],
        )
        .map_err(sql)?;
    if changed != 1 && !matches!(end, RunEnd::Abandoned) {
        return Err("This custom run cannot be released from its current state.".into());
    }
    Ok(())
}

fn insert_custom_event(db: &Transaction<'_>, id: &str, at: i64, body: &WbEvent) -> Result<i64> {
    if !supported_event(body) {
        return Err("Custom session history does not accept usage or cost.".into());
    }
    let seq = db
        .query_row(
            "insert into custom_events(thread_id,seq,at,body)
             select ?1,coalesce(max(seq),0)+1,?2,?3 from custom_events
             where thread_id=?1 and typeof(seq)='integer' and seq>0 returning seq",
            params![id, at, serde_json::to_string(body).map_err(sql)?],
            |row| row.get(0),
        )
        .map_err(sql)?;
    db.execute(
        "update custom_threads set updated_at=max(updated_at,?2) where id=?1",
        params![id, at],
    )
    .map_err(sql)?;
    Ok(seq)
}

fn push_custom_event(events: &mut Vec<CustomEvent>, previous: &mut Option<i64>, row: &Row<'_>) -> Result<()> {
    let at = row.get_ref(1).map_err(sql)?.as_i64().ok();
    let seq = row.get_ref(0).map_err(sql)?.as_i64().ok().filter(|seq| *seq > 0);
    let Some(seq) = seq else {
        events.push(CustomEvent {
            seq: None,
            at,
            body: CustomEventBody::Gap,
        });
        return Ok(());
    };
    let expected = previous.map_or(seq, |previous| previous.saturating_add(1));
    if seq > expected {
        events.push(CustomEvent {
            seq: Some(expected),
            at: None,
            body: CustomEventBody::Missing { through: seq - 1 },
        });
    }
    let body = match row.get_ref(2).map_err(sql)? {
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => match serde_json::from_slice::<Box<WbEvent>>(bytes) {
            Ok(event) if supported_event(&event) => CustomEventBody::Event(event),
            _ => CustomEventBody::Gap,
        },
        _ => CustomEventBody::Gap,
    };
    events.push(CustomEvent {
        seq: Some(seq),
        at,
        body,
    });
    *previous = Some(seq);
    Ok(())
}

fn supported_event(event: &WbEvent) -> bool {
    !matches!(
        event,
        WbEvent::Usage { .. } | WbEvent::TurnEnd { cost_usd: Some(_), .. }
    )
}
