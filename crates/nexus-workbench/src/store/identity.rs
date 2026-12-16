//! Keep unknown rows and bindings intact for builds that understand them.
use super::{Connection, Reader, Result, SessionAgent, Via, sql};
use rusqlite::{OptionalExtension, functions::FunctionFlags, types::ValueRef};

fn parsed(agent: ValueRef<'_>, via: ValueRef<'_>) -> Option<(SessionAgent, Via)> {
    Some((
        SessionAgent::parse(agent.as_str().ok()?)?,
        Via::parse(via.as_str().ok()?)?,
    ))
}

pub(super) fn display(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Text(bytes) if let Ok(text) = std::str::from_utf8(bytes) => text.to_owned(),
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
            use std::fmt::Write;
            let mut hex = String::from("X'");
            for byte in bytes {
                let _ = write!(hex, "{byte:02X}");
            }
            hex.push('\'');
            hex
        }
        ValueRef::Null => "NULL".into(),
        ValueRef::Integer(value) => value.to_string(),
        ValueRef::Real(value) => value.to_string(),
    }
}

pub(super) fn install(db: &Connection) -> Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_INNOCUOUS;
    db.create_scalar_function("known_identity", 2, flags, |ctx| {
        Ok(parsed(ctx.get_raw(0), ctx.get_raw(1)).is_some())
    })
    .map_err(sql)?;
    db.create_scalar_function("can_sync", 1, flags, |ctx| {
        Ok(ctx
            .get_raw(0)
            .as_str()
            .ok()
            .and_then(SessionAgent::parse)
            .is_some_and(crate::session_sync::syncs))
    })
    .map_err(sql)?;
    db.execute_batch(
        "create temp view if not exists known_threads as select * from main.threads where known_identity(agent, via);
        create temp view if not exists eligible_bindings as select s.* from main.session_sync_threads s
        join known_threads t on t.id=s.thread_id and t.scope=s.scope;",
    )
    .map_err(sql)
}

pub(super) fn unknown(agent: &str, via: &str) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(format!("Unknown session identity (agent {agent:?}, route {via:?}).").into())
}

/// Display only. No native session id or credentials are available here.
#[derive(Debug)]
pub struct UnknownThread {
    pub id: String,
    pub title: String,
    pub agent: String,
    pub via: String,
}

pub(crate) enum ChildIdentity {
    Missing,
    Foreign,
    Unknown,
    Known(SessionAgent, Via),
}

impl Reader {
    /// Check ownership before decoding a saved child. A foreign session must never receive a claim.
    pub(crate) fn child_identity(&self, id: &str, scope: &str) -> Result<ChildIdentity> {
        self.with(|db| {
            db.query_row("select scope,agent,via from threads where id=?1", [id], |row| {
                if row.get::<_, String>(0)? != scope {
                    return Ok(ChildIdentity::Foreign);
                }
                Ok(match parsed(row.get_ref(1)?, row.get_ref(2)?) {
                    Some((agent, via)) => ChildIdentity::Known(agent, via),
                    None => ChildIdentity::Unknown,
                })
            })
            .optional()
            .map_err(sql)
            .map(|value| value.unwrap_or(ChildIdentity::Missing))
        })
    }

    pub fn unknown_threads(&self, scope: &str) -> Result<Vec<UnknownThread>> {
        self.with(|db| {
            let mut stmt = db
                .prepare(
                    "select id,title,agent,via from threads
                where scope=?1 and not known_identity(agent,via) order by updated_at desc",
                )
                .map_err(sql)?;
            stmt.query_map([scope], |row| {
                Ok(UnknownThread {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    agent: display(row.get_ref(2)?),
                    via: display(row.get_ref(3)?),
                })
            })
            .map_err(sql)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql)
        })
    }
}
