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

pub use cache::{Access, NextRead, NoteView, ReviewPage, Reviewed, SyncState, WRITE_FORBIDDEN, is_stale, stale};
pub use outbox::{
    Draft, GENERATION_CHANGED, IN_REVIEW, Kept, NOT_SYNCED, Op, OpKind, OpState, Outcome, Request, SEND_WINDOW_SECS,
    Seen,
};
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

/// How long a write waits for another connection's write lock: the app and each session's tools open the same file.
pub(crate) const BUSY: std::time::Duration = std::time::Duration::from_secs(5);

/// A check every write runs inside its transaction, before it changes anything: a session call's deadline and write
/// admission. An error leaves the cache as it was.
pub type WriteGuard = std::sync::Arc<dyn Fn() -> io::Result<()> + Send + Sync>;

/// One account's cache of one project, with its outbox.
pub struct ProjectCache {
    db: Connection,
    /// Seconds since the Unix epoch. Tests set their own.
    clock: fn() -> u64,
    guard: Option<WriteGuard>,
    /// A session call's deadline: a write waits for the lock only until then.
    deadline: Option<std::time::Instant>,
}

const SCHEMA: &str = "
create table if not exists meta (key text primary key, value text not null);
create table if not exists notes (id text primary key, revision integer not null, note text not null);
create table if not exists tombstones (id text primary key, revision integer not null);
create table if not exists stage_notes (id text primary key, revision integer not null, note text not null);
create table if not exists stage_tombstones (id text primary key, revision integer not null);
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
    memory_generation integer,
    stable integer not null default 0,
    request text,
    after_op text
);
create index if not exists outbox_note on outbox (note_id, seq);
create table if not exists settled (op_id text primary key, at integer not null);
create trigger if not exists outbox_exit after delete on outbox begin
    insert or replace into settled (op_id, at) values (old.op_id, unixepoch());
end;
create trigger if not exists outbox_renamed after update of op_id on outbox when old.op_id != new.op_id begin
    insert or replace into settled (op_id, at) values (old.op_id, unixepoch());
end;
create table if not exists generation (id integer primary key check (id = 1), value integer not null);
insert or ignore into generation (id, value) values (1, 0);
insert or ignore into meta (key, value) values ('instance', lower(hex(randomblob(16))));
";

/// The layout [`SCHEMA`] makes, stored as the file's `user_version`. A later change to the schema bumps it and adds a
/// real migration from this one. No build made a cache before layout 1, so a file with another layout is one a
/// development build left: [`ProjectCache::open`] starts a fresh cache, which the next sync fills from Gateway, and
/// keeps a file with queued edits aside on disk, never deleting it.
const LAYOUT: i64 = 1;

/// What a cache file holds when it is opened.
enum Found {
    /// The current layout.
    Current,
    /// Nothing yet: a new file.
    New,
    /// Another layout, with this many queued edits.
    Earlier { queued: i64 },
}

fn found(db: &Connection) -> io::Result<Found> {
    let layout: i64 = db
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(sql)?;
    if layout == LAYOUT {
        return Ok(Found::Current);
    }
    let tables: i64 = db
        .query_row("select count(*) from sqlite_master where type = 'table'", [], |row| {
            row.get(0)
        })
        .map_err(sql)?;
    if tables == 0 {
        return Ok(Found::New);
    }
    let has_outbox: bool = db
        .query_row(
            "select exists (select 1 from sqlite_master where type = 'table' and name = 'outbox')",
            [],
            |row| row.get(0),
        )
        .map_err(sql)?;
    let queued = if has_outbox {
        db.query_row("select count(*) from outbox", [], |row| row.get(0))
            .map_err(sql)?
    } else {
        0
    };
    Ok(Found::Earlier { queued })
}

/// Move a cache of an earlier layout out of the way. One with queued edits is first copied whole, what its WAL holds
/// included, to a new file `<name>.pre-v1-<seconds>[-n]` that no earlier copy has; only then is the old file removed.
/// One with no queued edit is just removed: Gateway has every note. If this stops part way, the old file is still
/// there, and the next open copies it again.
fn set_aside(db: Connection, path: &Path, queued: i64, now: u64) -> io::Result<()> {
    if queued > 0 {
        let kept = (0..)
            .map(|n| {
                let mut kept = path.as_os_str().to_owned();
                kept.push(if n == 0 {
                    format!(".pre-v1-{now}")
                } else {
                    format!(".pre-v1-{now}-{n}")
                });
                PathBuf::from(kept)
            })
            .find(|kept| !kept.exists())
            .ok_or_else(|| io::Error::other("No name is free for the old project memory cache."))?;
        // SQLite takes the copy's name as text. A name that is not valid UTF-8 would reach it changed, and the copy
        // could land elsewhere: refuse, and leave the old file as it is.
        let Some(to) = kept.to_str() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The project memory cache's folder name is not valid UTF-8, so its queued edits can't be copied aside.",
            ));
        };
        db.execute("vacuum into ?1", [to]).map_err(sql)?;
        eprintln!(
            "A project memory cache from an earlier build had {queued} queued edits. It was copied aside, and a new cache starts."
        );
    }
    drop(db);
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        crate::remove(Path::new(&file))?;
    }
    Ok(())
}

fn connect(path: &Path) -> io::Result<Connection> {
    let db = Connection::open(path).map_err(sql)?;
    // The person's app and each session's tools open the same file.
    db.busy_timeout(BUSY).map_err(sql)?;
    db.pragma_update(None, "journal_mode", "wal").map_err(sql)?;
    // A deleted note's text is overwritten, not left in free pages.
    db.pragma_update(None, "secure_delete", "on").map_err(sql)?;
    Ok(db)
}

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

    /// The mark a sign-out leaves under the memory root until every cache there is gone. While it is there, no cache
    /// opens: a cache that would not go never comes back.
    pub fn sign_out_mark(root: &Path) -> PathBuf {
        root.join("sign-out-pending")
    }

    /// Where the mark goes when the memory root takes no file: beside the root, outside it.
    pub fn sign_out_mark_beside(root: &Path) -> PathBuf {
        root.with_extension("sign-out-pending")
    }

    /// Whether a sign-out's cleanup is unfinished under memory root `root`: either mark is there, or a mark can't be
    /// looked up, which counts as there.
    pub fn sign_out_pending_at(root: &Path) -> bool {
        [Self::sign_out_mark(root), Self::sign_out_mark_beside(root)]
            .iter()
            .any(|mark| match fs::symlink_metadata(mark) {
                Ok(_) => true,
                Err(error) => error.kind() != io::ErrorKind::NotFound,
            })
    }

    /// Whether a sign-out's cleanup is unfinished under the memory root of the cache at `path` ([`Self::path`]).
    pub fn sign_out_pending(path: &Path) -> bool {
        path.ancestors().nth(3).is_some_and(Self::sign_out_pending_at)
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
        let mut db = connect(path)?;
        // Only the person's app opens a cache this way, one project at a time, so a replacement runs alone.
        if let Found::Earlier { queued } = found(&db)? {
            set_aside(db, path, queued, now())?;
            db = connect(path)?;
        }
        db.execute_batch(SCHEMA).map_err(sql)?;
        db.pragma_update(None, "user_version", LAYOUT).map_err(sql)?;
        Ok(Self {
            db,
            clock: now,
            guard: None,
            deadline: None,
        })
    }

    /// Open the cache at `path` only if it exists: a session's tools never create one, even when the app removes it
    /// while they look.
    pub fn open_existing(path: &Path) -> io::Result<Option<Self>> {
        use rusqlite::OpenFlags;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db = match Connection::open_with_flags(path, flags) {
            Ok(db) => db,
            Err(rusqlite::Error::SqliteFailure(error, _)) if error.code == rusqlite::ErrorCode::CannotOpen => {
                return Ok(None);
            }
            Err(error) => return Err(sql(error)),
        };
        db.busy_timeout(BUSY).map_err(sql)?;
        db.pragma_update(None, "secure_delete", "on").map_err(sql)?;
        // A file the app has not set up yet holds no cache; nor does one of another layout, which only the app's
        // [`ProjectCache::open`] replaces. A session's tools never move or remake a file.
        let ready = matches!(found(&db)?, Found::Current);
        Ok(ready.then_some(Self {
            db,
            clock: now,
            guard: None,
            deadline: None,
        }))
    }

    /// This cache file's own ID, made when the file is made. A session's tools bind to it, so after a sign-out and a
    /// new sign-in they never reach the new file by its old path. None once the file was emptied for removal.
    pub fn instance(&self) -> io::Result<Option<String>> {
        cache::meta(&self.db, "instance")
    }

    /// Run `guard` in every write's transaction before it changes anything ([`WriteGuard`]).
    pub fn guarded(mut self, guard: Option<WriteGuard>) -> Self {
        self.guard = guard;
        self
    }

    /// Wait for the write lock only until `deadline`, a session call's: a write that can't take it by then fails, and
    /// changes nothing.
    pub fn until(mut self, deadline: Option<std::time::Instant>) -> Self {
        self.deadline = deadline;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_clock(mut self, clock: fn() -> u64) -> Self {
        self.clock = clock;
        self
    }

    /// Remove one project's cache and outbox: the project was removed from this computer. First it empties the file
    /// and takes access away in one transaction, so a session that still has it open shows and queues nothing.
    pub fn remove(path: &Path) -> io::Result<()> {
        if let Some(mut cache) = Self::open_existing(path)? {
            let tx = cache.write()?;
            cache::forget_notes(&tx)?;
            for statement in ["delete from outbox", "delete from settled", "delete from meta"] {
                tx.execute(statement, []).map_err(sql)?;
            }
            cache::advance(&tx)?;
            tx.commit().map_err(sql)?;
        }
        for suffix in ["", "-wal", "-shm"] {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
            crate::remove(Path::new(&file))?;
        }
        Ok(())
    }

    /// Remove every cache of an account: it signed out.
    pub fn remove_account(root: &Path, account: &str) -> io::Result<()> {
        let dir = Self::account_dir(root, account);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_some_and(|extension| extension == "db") {
                Self::remove(&path)?;
            }
        }
        crate::remove_dir(&dir)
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
