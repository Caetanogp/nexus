//! Synced project memory: a local copy of a Gateway project's notes, and an outbox of edits on their way to it.
//!
//! Gateway is the authority for a project that turned project memory on. Each client keeps this cache, per account
//! and project, in one SQLite file, so a cloud host (cache only) and Desktop (cache and outbox) share the code. The
//! memory tools of a session and the person's app open the same file: the tools read notes and queue edits, and the
//! app applies Gateway's snapshot and change feed and sends the queued edits.
//!
//! The rules come from the Gateway contract (`docs/project-memory.md` in Gateway):
//! - A change is applied only when its revision is higher than the one held, so applying it twice changes nothing.
//!   The applied notes and the next cursor are written in one transaction.
//! - Each queued edit has an operation ID, sent as its `Idempotency-Key`, and the revision it was based on. A retry
//!   sends the same ID and body, so a lost answer is replayed, never applied twice.
//! - A queued delete hides its note at once. A refused edit keeps its draft for the person to review. An edit never
//!   creates a note that is gone.
//!
//! This crate makes no network calls. The person's app maps Gateway's answers onto [`Change`] and [`Outcome`].

mod cache;
mod outbox;
mod reconcile;

pub use cache::{Access, NoteView, SyncState, is_stale, stale};
pub use outbox::{Draft, Op, OpKind, OpState, Outcome};
pub use reconcile::Reconciled;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

/// How long a client may stay away: Gateway keeps feed entries, tombstones and write receipts this long. A queued
/// create older than this may have committed without a receipt left to replay it, so it waits for the person.
pub const OFFLINE_WINDOW_SECS: u64 = 30 * 24 * 60 * 60;
/// Gateway's limit on a note title.
pub const TITLE_CHARS: usize = 200;

/// Who made a change, as Gateway records it. Never sent by a client.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provenance {
    /// `human`, `session`, `bot` or `imported`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_source: Option<String>,
}

/// A project note as Gateway serves it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectNote {
    pub id: String,
    pub revision: i64,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<Provenance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<Provenance>,
}

/// What a delete leaves: the ID and the final revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tombstone {
    pub id: String,
    pub revision: i64,
}

/// One entry of Gateway's change feed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Change {
    Upsert { note: Box<ProjectNote> },
    Delete { tombstone: Tombstone },
}

/// A note's title, the same in every client: its name, else its description, else the first non-empty line of its
/// text, cut to [`TITLE_CHARS`].
pub fn title_for(name: Option<&str>, description: Option<&str>, text: &str) -> String {
    let first = |text: Option<&str>| {
        text.and_then(|text| text.lines().map(str::trim).find(|line| !line.is_empty()))
            .map(str::to_owned)
    };
    let title = first(name)
        .or_else(|| first(description))
        .or_else(|| first(Some(text)))
        .unwrap_or_else(|| "Untitled note".into());
    title.chars().take(TITLE_CHARS).collect()
}

/// The namespace of [`stable_id`]'s UUIDv5s.
const STABLE_IDS: uuid::Uuid = uuid::Uuid::from_u128(0x6f0c_1b9e_5a4d_4e27_9c3a_2d1f_8b7e_6a51);

/// An ID derived from its parts, the same at every retry: a copied note's ID, or a relayed write's operation ID, so
/// sending it again replays it instead of making a second note.
pub fn stable_id(parts: &[&str]) -> String {
    uuid::Uuid::new_v5(&STABLE_IDS, parts.join("\u{1f}").as_bytes()).to_string()
}

/// One account's cache of one project, with its outbox.
pub struct ProjectCache {
    db: Connection,
    /// Seconds since the Unix epoch. Tests set their own.
    clock: fn() -> u64,
}

const SCHEMA: &str = "
create table if not exists meta (key text primary key, value text not null);
create table if not exists notes (id text primary key, revision integer not null, note text not null);
create table if not exists tombstones (id text primary key, revision integer not null);
create table if not exists snapshot_stage (id text primary key, revision integer not null, note text not null);
create table if not exists outbox (
    op_id text primary key,
    seq integer not null,
    note_id text not null,
    kind text not null,
    base_revision integer,
    draft text,
    state text not null default 'pending',
    conflict_revision integer,
    conflict_deleted integer not null default 0,
    refused text,
    created_at integer not null,
    attempts integer not null default 0,
    memory_generation integer
);
create index if not exists outbox_note on outbox (note_id, seq);
create table if not exists settled (op_id text primary key, at integer not null);
create table if not exists generation (id integer primary key check (id = 1), value integer not null);
insert or ignore into generation (id, value) values (1, 0);
";

impl ProjectCache {
    /// The folder of one account's caches. `account` is the signed-in account's own key (Gateway, person and
    /// organization), so two accounts on one computer never share a cache.
    pub fn account_dir(root: &Path, account: &str) -> PathBuf {
        root.join("projects").join(crate::hash(account))
    }

    /// Where one account keeps one project's cache, under the memory root.
    pub fn path(root: &Path, account: &str, project: &str) -> PathBuf {
        Self::account_dir(root, account).join(format!("{}.db", crate::hash(project)))
    }

    pub fn open(path: &Path) -> io::Result<Self> {
        if let Some(dir) = path.parent() {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(dir)?;
        }
        let db = Connection::open(path).map_err(sql)?;
        // The person's app and each session's tools open the same file.
        db.busy_timeout(std::time::Duration::from_secs(5)).map_err(sql)?;
        db.pragma_update(None, "journal_mode", "wal").map_err(sql)?;
        db.execute_batch(SCHEMA).map_err(sql)?;
        Ok(Self { db, clock: now })
    }

    /// Open the cache at `path` only if it exists: a session's tools never create one.
    pub fn open_existing(path: &Path) -> io::Result<Option<Self>> {
        if !path.is_file() {
            return Ok(None);
        }
        Self::open(path).map(Some)
    }

    #[cfg(test)]
    pub(crate) fn with_clock(mut self, clock: fn() -> u64) -> Self {
        self.clock = clock;
        self
    }

    /// Remove one project's cache and outbox: the project was removed from this computer.
    pub fn remove(path: &Path) -> io::Result<()> {
        for suffix in ["", "-wal", "-shm"] {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
            crate::remove(Path::new(&file))?;
        }
        Ok(())
    }

    /// Remove every cache of an account: it signed out.
    pub fn remove_account(root: &Path, account: &str) -> io::Result<()> {
        crate::remove_dir(&Self::account_dir(root, account))
    }

    fn meta(&self, key: &str) -> io::Result<Option<String>> {
        use rusqlite::OptionalExtension;
        self.db
            .query_row("select value from meta where key = ?1", [key], |row| row.get(0))
            .optional()
            .map_err(sql)
    }
}

pub(crate) fn sql(error: rusqlite::Error) -> io::Error {
    io::Error::other(error)
}

pub(crate) fn json(error: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

fn now() -> u64 {
    crate::now().as_secs()
}

#[cfg(test)]
mod outbox_tests;
#[cfg(test)]
mod tests;
