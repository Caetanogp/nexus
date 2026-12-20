//! The cloud machine's record of each project-memory write it sent to Gateway, so an agent's retry with the same
//! `operationId` sends the same bytes, after a pull moved the cache and after a host restart. It is no outbox: nothing
//! here is ever sent on its own.
//!
//! - Metadata (operation, thread, note, generation, state, time) holds no note text. It outlives a purge, so a retry of a
//!   Gateway write is never taken for a new legacy one.
//! - Text (the arguments, the request and its answer) goes when the note is deleted or missing from a snapshot, when
//!   the cache is purged, and when the memory generation moves. The host clears it before it applies the same change
//!   to the cache, so a crash in between leaves less text, never more.
//! - Records go after [`super::request::RETRY_DAYS`].

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use super::request::{RETRY_DAYS, WriteRequest};

/// What a record keeps of a call's arguments. A delete keeps only the fields that name it (the note, its version and
/// the operation), so its record holds no note text even when the call carried more.
pub(crate) fn kept_arguments(method: Option<&str>, arguments: &Value) -> Value {
    if method != Some("DELETE") {
        return arguments.clone();
    }
    let mut kept = serde_json::Map::new();
    for field in ["id", "version", nexus_workbench::memory::OPERATION_ID] {
        if let Some(value) = arguments.get(field) {
            kept.insert(field.to_string(), value.clone());
        }
    }
    Value::Object(kept)
}

/// The records whose text a delete clears: every one but a delete's, which holds no note text.
const HOLDS_TEXT: &str = "(request IS NULL OR json_extract(request, '$.method') IS NOT 'DELETE')";

/// Where a recorded write stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Sent, with no answer that settles it.
    Pending,
    /// Gateway committed it; the stored answer is the tool's.
    Confirmed,
    /// Gateway refused it; the stored answer is the tool's.
    Refused,
    /// Its generation is gone (the project's notes were purged): it is never sent again.
    Void,
}

impl Stage {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Confirmed => "confirmed",
            Self::Refused => "refused",
            Self::Void => "void",
        }
    }

    fn parse(text: &str) -> Self {
        match text {
            "confirmed" => Self::Confirmed,
            "refused" => Self::Refused,
            "void" => Self::Void,
            _ => Self::Pending,
        }
    }
}

/// A recorded write. `arguments`, `request` and `answer` are None once its text went.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Operation {
    pub id: String,
    pub thread: String,
    pub note: String,
    pub generation: u64,
    pub stage: Stage,
    pub arguments: Option<Value>,
    pub request: Option<WriteRequest>,
    pub answer: Option<Value>,
}

pub(crate) struct Operations {
    db: Mutex<Connection>,
}

impl Operations {
    pub(crate) fn open(path: &Path) -> rusqlite::Result<Self> {
        Self::with(Connection::open(path)?)
    }

    /// Records that last only while the host runs: the host uses them when the file cannot open, so its calls stay on
    /// the project's memory and never fall back to the legacy path.
    pub(crate) fn in_memory() -> rusqlite::Result<Self> {
        Self::with(Connection::open_in_memory()?)
    }

    /// The connection. The project's lock already serializes every use; this lock only makes the records `Sync`, so a
    /// pull that holds them across an await can run on any thread.
    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn with(db: Connection) -> rusqlite::Result<Self> {
        // Cleared text is overwritten in the file, not only unlinked from the table, as in the project cache.
        db.execute_batch(
            "PRAGMA secure_delete = ON;
            CREATE TABLE IF NOT EXISTS operations (
                id TEXT PRIMARY KEY,
                thread TEXT NOT NULL,
                note TEXT NOT NULL,
                generation INTEGER NOT NULL,
                stage TEXT NOT NULL,
                made_at INTEGER NOT NULL,
                arguments TEXT,
                request TEXT,
                answer TEXT
            );
            CREATE INDEX IF NOT EXISTS operations_note ON operations (note);
            CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value INTEGER NOT NULL);",
        )?;
        Ok(Self { db: Mutex::new(db) })
    }

    /// Records `request` for operation `id` of `thread`, before it is sent. An operation already recorded keeps its
    /// first record: the caller reads it with [`Operations::get`].
    pub(crate) fn begin(
        &self,
        id: &str,
        thread: &str,
        arguments: &Value,
        request: &WriteRequest,
        now_secs: u64,
    ) -> rusqlite::Result<()> {
        let request_text = serde_json::to_string(request).expect("a request is JSON");
        let arguments = kept_arguments(Some(request.method.as_str()), arguments);
        self.db().execute(
            "INSERT OR IGNORE INTO operations (id, thread, note, generation, stage, made_at, arguments, request)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                thread,
                request.note,
                request.generation as i64,
                Stage::Pending.as_str(),
                now_secs as i64,
                arguments.to_string(),
                request_text,
            ],
        )?;
        Ok(())
    }

    pub(crate) fn get(&self, id: &str) -> rusqlite::Result<Option<Operation>> {
        self.db()
            .query_row(
                "SELECT id, thread, note, generation, stage, arguments, request, answer FROM operations WHERE id = ?1",
                params![id],
                |row| {
                    fn json<T: serde::de::DeserializeOwned>(text: Option<String>) -> Option<T> {
                        text.and_then(|text| serde_json::from_str(&text).ok())
                    }
                    Ok(Operation {
                        id: row.get(0)?,
                        thread: row.get(1)?,
                        note: row.get(2)?,
                        generation: row.get::<_, i64>(3)? as u64,
                        stage: Stage::parse(&row.get::<_, String>(4)?),
                        arguments: json(row.get(5)?),
                        request: json(row.get(6)?),
                        answer: json(row.get(7)?),
                    })
                },
            )
            .optional()
    }

    /// Gateway settled operation `id`: `stage` is [`Stage::Confirmed`] or [`Stage::Refused`], `answer` the tool's.
    pub(crate) fn settle(&self, id: &str, stage: Stage, answer: &Value) -> rusqlite::Result<()> {
        self.db().execute(
            "UPDATE operations SET stage = ?2, answer = ?3 WHERE id = ?1 AND stage = 'pending'",
            params![id, stage.as_str(), answer.to_string()],
        )?;
        Ok(())
    }

    /// The notes `notes` were deleted: their operations keep no text. A delete's own record holds none (its arguments
    /// name the note and its version), so it stays whole: its retry, after a pull saw its tombstone, still replays.
    pub(crate) fn forget_notes<'a>(&self, notes: impl IntoIterator<Item = &'a str>) -> rusqlite::Result<()> {
        let db = self.db();
        let tx = db.unchecked_transaction()?;
        for note in notes {
            tx.execute(
                &format!("UPDATE operations SET arguments = NULL, request = NULL, answer = NULL WHERE note = ?1 AND {HOLDS_TEXT}"),
                params![note],
            )?;
        }
        tx.commit()
    }

    /// A snapshot holds the live notes `live`: every other note's operations keep no text, whether or not the cache
    /// ever held that note.
    pub(crate) fn keep_only<'a>(&self, live: impl IntoIterator<Item = &'a str>) -> rusqlite::Result<()> {
        let db = self.db();
        let tx = db.unchecked_transaction()?;
        tx.execute_batch("CREATE TEMP TABLE IF NOT EXISTS live (note TEXT PRIMARY KEY); DELETE FROM live;")?;
        for note in live {
            tx.execute("INSERT OR IGNORE INTO live (note) VALUES (?1)", params![note])?;
        }
        tx.execute(
            &format!(
                "UPDATE operations SET arguments = NULL, request = NULL, answer = NULL
                 WHERE note NOT IN (SELECT note FROM live) AND {HOLDS_TEXT}"
            ),
            [],
        )?;
        tx.execute("DELETE FROM live", [])?;
        tx.commit()
    }

    /// The project's memory is at `generation`, as Gateway said: every older operation is void and keeps no text.
    pub(crate) fn void_before(&self, generation: u64) -> rusqlite::Result<()> {
        let db = self.db();
        let tx = db.unchecked_transaction()?;
        tx.execute(
            "UPDATE operations SET stage = 'void', arguments = NULL, request = NULL, answer = NULL
             WHERE generation < ?1",
            params![generation as i64],
        )?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('generation', ?1)
             ON CONFLICT (key) DO UPDATE SET value = max(value, excluded.value)",
            params![generation as i64],
        )?;
        tx.commit()
    }

    /// The newest memory generation Gateway named to this machine, if any.
    pub(crate) fn generation(&self) -> rusqlite::Result<Option<u64>> {
        self.db()
            .query_row("SELECT value FROM meta WHERE key = 'generation'", [], |row| {
                row.get::<_, i64>(0)
            })
            .optional()
            .map(|generation| generation.and_then(|generation| u64::try_from(generation).ok()))
    }

    /// The cache was purged: no operation keeps text. The metadata stays.
    pub(crate) fn purge_text(&self) -> rusqlite::Result<()> {
        self.db().execute(
            "UPDATE operations SET arguments = NULL, request = NULL, answer = NULL",
            [],
        )?;
        Ok(())
    }

    /// Drops the operations too old to try again.
    pub(crate) fn prune(&self, now_secs: u64) -> rusqlite::Result<()> {
        let oldest = now_secs.saturating_sub(RETRY_DAYS * 24 * 60 * 60) as i64;
        self.db()
            .execute("DELETE FROM operations WHERE made_at < ?1", params![oldest])?;
        Ok(())
    }

    /// Every text this table holds, for tests that check none is left.
    #[cfg(test)]
    pub(crate) fn texts(&self) -> Vec<String> {
        let db = self.db();
        let mut statement = db
            .prepare("SELECT coalesce(arguments, '') || coalesce(request, '') || coalesce(answer, '') FROM operations")
            .expect("a query");
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .expect("rows")
            .filter_map(Result::ok)
            .filter(|text| !text.is_empty())
            .collect()
    }
}

#[cfg(test)]
#[path = "operations_tests.rs"]
mod tests;
