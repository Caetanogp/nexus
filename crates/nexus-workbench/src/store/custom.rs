//! Local profile history. Older builds recover every busy row in threads, regardless of agent.
//! Keep both the session and its log outside that table and the legacy sync and search indexes.

use super::{Result, Store, ThreadStatus, params, sql};
use crate::event::WbEvent;
use rusqlite::OptionalExtension;
use uuid::Uuid;

pub(super) const SCHEMA: &str = "
create table if not exists custom_threads (
  id text primary key not null,
  scope text not null check(length(trim(scope))>0),
  installation blob not null check(length(installation)=16 and installation<>zeroblob(16)),
  owner blob not null check(length(owner)=16 and owner<>zeroblob(16)),
  profile text not null check(length(profile)>0),
  revision text not null check(length(revision)>0),
  native_id text not null check(length(native_id)>0),
  project_id text not null,
  title text not null,
  status text not null,
  unique(scope,installation,owner,profile,native_id)
);
create table if not exists custom_events (
  thread_id text not null,
  seq integer not null,
  at integer not null,
  body text not null,
  primary key(thread_id,seq)
);";

/// Construct this from the active workbench scope and trusted local account, never from an agent declaration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistoryScope {
    workbench: String,
    installation: Uuid,
    user: Uuid,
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
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Transcript {
    pub scope: HistoryScope,
    pub profile: String,
    pub native_id: String,
}

#[derive(Debug)]
pub struct CustomThread {
    pub transcript: Transcript,
    /// The approved profile revision at creation. A change requires a fresh session.
    pub revision: String,
    pub project_id: String,
    pub title: String,
    pub status: ThreadStatus,
}

#[derive(Debug)]
pub struct CustomEvent {
    pub seq: i64,
    pub at: i64,
    pub body: WbEvent,
}

impl Store {
    pub fn insert_custom(&self, thread: &CustomThread) -> Result<()> {
        let key = &thread.transcript;
        self.db
            .execute(
                "insert into custom_threads(id,scope,installation,owner,profile,native_id,revision,project_id,title,status)
                 values(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![
                    uuid::Uuid::now_v7().to_string(),
                    key.scope.workbench,
                    key.scope.installation.as_bytes(),
                    key.scope.user.as_bytes(),
                    key.profile,
                    key.native_id,
                    thread.revision,
                    thread.project_id,
                    thread.title,
                    thread.status.as_str()
                ],
            )
            .map_err(sql)?;
        Ok(())
    }

    pub fn custom_threads(&self, scope: &HistoryScope) -> Result<Vec<CustomThread>> {
        let mut stmt = self
            .db
            .prepare(
                "select profile,native_id,revision,project_id,title,status
             from custom_threads where scope=?1 and installation=?2 and owner=?3 order by id desc",
            )
            .map_err(sql)?;
        stmt.query_map(
            params![scope.workbench, scope.installation.as_bytes(), scope.user.as_bytes()],
            |row| {
                Ok(CustomThread {
                    transcript: Transcript {
                        scope: scope.clone(),
                        profile: row.get(0)?,
                        native_id: row.get(1)?,
                    },
                    revision: row.get(2)?,
                    project_id: row.get(3)?,
                    title: row.get(4)?,
                    status: ThreadStatus::parse(&row.get::<_, String>(5)?),
                })
            },
        )
        .map_err(sql)?
        .collect::<rusqlite::Result<_>>()
        .map_err(sql)
    }

    fn custom_id(&self, key: &Transcript) -> Result<String> {
        self.db
            .query_row(
                "select id from custom_threads where scope=?1 and installation=?2 and owner=?3 and profile=?4 and native_id=?5",
                params![key.scope.workbench,key.scope.installation.as_bytes(),key.scope.user.as_bytes(),key.profile,key.native_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)?
            .ok_or_else(|| "Unknown custom session.".into())
    }

    /// Commit the normalized event and its resulting status together.
    pub fn append_custom(&self, key: &Transcript, at: i64, body: &WbEvent, status: ThreadStatus) -> Result<i64> {
        let tx =
            rusqlite::Transaction::new_unchecked(&self.db, rusqlite::TransactionBehavior::Immediate).map_err(sql)?;
        let id = self.custom_id(key)?;
        if matches!(body, WbEvent::Usage { .. } | WbEvent::TurnEnd { cost_usd: Some(_), .. }) {
            return Err("Custom session history does not accept usage or cost.".into());
        }
        let seq = tx
            .query_row(
                "insert into custom_events(thread_id,seq,at,body)
            select ?1,coalesce(max(seq),0)+1,?2,?3 from custom_events where thread_id=?1 returning seq",
                params![id, at, serde_json::to_string(body).map_err(sql)?],
                |row| row.get(0),
            )
            .map_err(sql)?;
        tx.execute(
            "update custom_threads set status=?2 where id=?1",
            params![id, status.as_str()],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
        Ok(seq)
    }

    pub fn custom_events(&self, key: &Transcript) -> Result<Vec<CustomEvent>> {
        let id = self.custom_id(key)?;
        let mut stmt = self
            .db
            .prepare("select seq,at,body from custom_events where thread_id=?1 order by seq")
            .map_err(sql)?;
        let mut rows = stmt.query([id]).map_err(sql)?;
        let mut events = Vec::new();
        while let Some(row) = rows.next().map_err(sql)? {
            events.push(CustomEvent {
                seq: row.get(0).map_err(sql)?,
                at: row.get(1).map_err(sql)?,
                body: serde_json::from_str(&row.get::<_, String>(2).map_err(sql)?).map_err(sql)?,
            });
        }
        Ok(events)
    }

    pub fn delete_custom(&self, key: &Transcript) -> Result<()> {
        let tx =
            rusqlite::Transaction::new_unchecked(&self.db, rusqlite::TransactionBehavior::Immediate).map_err(sql)?;
        let id = self.custom_id(key)?;
        tx.execute("delete from custom_events where thread_id=?1", [&id])
            .map_err(sql)?;
        tx.execute("delete from custom_threads where id=?1", [id])
            .map_err(sql)?;
        tx.commit().map_err(sql)
    }
}
