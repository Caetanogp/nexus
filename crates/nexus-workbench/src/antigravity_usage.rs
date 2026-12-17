//! Reads Antigravity's per-call token counts from `gen_metadata` in its conversation database.
//! Only the row index and usage fields are decoded. The reader skips all other fields.
//! The CLI and workbench use the same row index to identify a call.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

/// The largest count a row may carry; a larger one is taken for a misread field.
pub const MAX_COUNT: u64 = 10_000_000;

/// How long a read waits for a lock another process holds on the conversation file.
const BUSY_TIMEOUT: Duration = Duration::from_millis(500);

/// How many of the newest conversations `--continue` may have resumed, read before the run.
const NEWEST_RESUMABLE: usize = 3;

/// The reason when the run's baseline is not known (the fixture's "no baseline").
const NO_BASELINE: &str = "the conversation's rows before the run are not known";

/// One model call this run made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record {
    pub idx: i64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
}

/// What the run's conversation file says about its usage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Usage {
    /// Every call this run made, in order; empty when it made none.
    Known(Vec<Record>),
    /// Why nothing is reported.
    Unknown(String),
}

impl Usage {
    pub fn unknown(reason: impl Into<String>) -> Usage {
        Usage::Unknown(reason.into())
    }
}

/// The conversations folder as it was before `agy` started: which files it held, and the highest `idx` of each
/// conversation the run may resume.
#[derive(Debug, Default)]
pub struct Before {
    conversations: Option<PathBuf>,
    /// The conversation ids with a file before the run; `None` when the folder could not be listed.
    files: Option<BTreeSet<String>>,
    baselines: HashMap<String, i64>,
}

impl Before {
    /// Read before `agy` starts. `named` is the conversation `--conversation <id>` resumes; `continued` says the run
    /// resumes the latest one (`--continue`), which is one of the [`NEWEST_RESUMABLE`] files changed last.
    pub fn take(conversations: Option<PathBuf>, named: Option<&str>, continued: bool) -> Before {
        let Some(dir) = conversations else {
            return Before::default();
        };
        // Every conversation's name counts as there before the run, whatever its metadata says: one missed here would
        // read as created by the run, and its whole history would be reported. The times only order `--continue`'s.
        let listed: Option<Vec<(Option<std::time::SystemTime>, String)>> = match std::fs::read_dir(&dir) {
            Ok(entries) => entries
                .map(|entry| {
                    let entry = entry.ok()?;
                    let name = entry.file_name().into_string().ok();
                    let Some(id) = name
                        .as_deref()
                        .and_then(|name| name.strip_suffix(".db"))
                        .filter(|id| is_uuid(id))
                    else {
                        return Some(None);
                    };
                    let modified = entry.metadata().and_then(|meta| meta.modified()).ok();
                    Some(Some((modified, id.to_string())))
                })
                // An entry the folder could not list makes the listing unknown.
                .collect::<Option<Vec<_>>>()
                .map(|entries| entries.into_iter().flatten().collect()),
            // `agy` has never run here: whatever conversation the run writes, it creates.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
            Err(_) => None,
        };
        let resumable: Vec<String> = match (named.filter(|id| is_uuid(id)), continued, &listed) {
            (Some(id), _, _) => vec![id.to_string()],
            (None, true, Some(listed)) => {
                let mut newest = listed.clone();
                // Newest first; a file without a time sorts last.
                newest.sort_by_key(|entry| std::cmp::Reverse(entry.0));
                newest.into_iter().take(NEWEST_RESUMABLE).map(|(_, id)| id).collect()
            }
            _ => Vec::new(),
        };
        let baselines = resumable
            .into_iter()
            .filter_map(|id| {
                let max = max_idx(&file_of(&dir, &id))?;
                Some((id, max))
            })
            .collect();
        Before {
            files: listed.map(|listed| listed.into_iter().map(|(_, id)| id).collect()),
            conversations: Some(dir),
            baselines,
        }
    }

    /// The highest `idx` conversation `id` had before the run: read then for a conversation it resumed, -1 for one
    /// whose file the run created. `None` when neither is known.
    pub fn baseline(&self, id: &str) -> Option<i64> {
        if let Some(max) = self.baselines.get(id) {
            return Some(*max);
        }
        match &self.files {
            Some(files) if !files.contains(id) => Some(-1),
            _ => None,
        }
    }
}

fn file_of(conversations: &Path, id: &str) -> PathBuf {
    conversations.join(format!("{id}.db"))
}

impl Before {
    pub(crate) fn path(&self, id: &str) -> Option<PathBuf> {
        let dir = self.conversations.as_deref()?;
        is_uuid(id).then(|| file_of(dir, id))
    }

    pub fn read(&self, conversation: Option<&str>) -> Usage {
        let Some((id, path)) = conversation.and_then(|id| Some((id, self.path(id)?))) else {
            return Usage::unknown("the run's conversation is not known");
        };
        read(&path, self.baseline(id))
    }
}

/// The hyphenated UUID form used by agy for conversation files and resume commands.
pub fn is_uuid(text: &str) -> bool {
    text.len() == 36 && uuid::Uuid::try_parse(text).is_ok()
}

/// The calls above `baseline` in the conversation file at `path`. Rows at or below the baseline are never decoded.
/// One row in doubt makes the whole run unknown: a partial report would undercount.
pub fn read(path: &Path, baseline: Option<i64>) -> Usage {
    read_through(path, baseline, i64::MAX)
}

pub(crate) fn read_through(path: &Path, baseline: Option<i64>, through: i64) -> Usage {
    let Some(baseline) = baseline else {
        return Usage::unknown(NO_BASELINE);
    };
    let rows = match new_rows(path, baseline, through) {
        Ok(rows) => rows,
        Err(reason) => return Usage::Unknown(reason),
    };
    let mut records = Vec::with_capacity(rows.len());
    let mut last = baseline;
    for (idx, row) in rows {
        if idx <= last {
            return Usage::unknown("the conversation's rows are not in increasing idx order");
        }
        last = idx;
        let Ok(row) = row else {
            return Usage::unknown(format!("row {idx} could not be decoded"));
        };
        let usage = row.usage;
        let Some(input) = usage.input else {
            return Usage::unknown(format!("row {idx} has no input count (1.4.2)"));
        };
        let Some(output) = usage.output else {
            return Usage::unknown(format!("row {idx} has no output count (1.4.3)"));
        };
        let (cache_read, cache_write) = (usage.cache_read.unwrap_or(0), usage.cache_write.unwrap_or(0));
        let counts = [
            Some(input),
            Some(output),
            Some(cache_read),
            Some(cache_write),
            usage.thinking,
            usage.response,
        ];
        if counts.into_iter().flatten().any(|count| count > MAX_COUNT) {
            return Usage::unknown(format!("row {idx} has a count above 10,000,000"));
        }
        // `agy`'s output count is its thinking plus its response: a row where both are present and the sum differs
        // was not written the way this reader reads it.
        if let (Some(thinking), Some(response)) = (usage.thinking, usage.response)
            && thinking + response != output
        {
            return Usage::unknown(format!(
                "row {idx}'s output count is not its thinking plus response counts"
            ));
        }
        records.push(Record {
            idx,
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cache_read,
            cache_creation_tokens: cache_write,
        });
    }
    Usage::Known(records)
}

/// Opens `agy`'s file without writing to it or taking a write lock, and with its write-ahead log read too (no
/// `immutable=1`, which would skip the log's newest rows).
fn open(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(BUSY_TIMEOUT)?;
    Ok(db)
}

/// The columns of `gen_metadata` this reader knows, in order.
const COLUMNS: [&str; 3] = ["idx", "data", "size"];

/// Whether the file has `gen_metadata` with the known columns; the reason when not.
fn check_table(db: &Connection) -> Result<(), String> {
    let columns: Vec<String> = db
        .prepare("PRAGMA table_info(gen_metadata)")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<String>>>()
        })
        .map_err(|_| "the conversation file could not be read".to_string())?;
    if columns.is_empty() {
        return Err("the conversation file has no gen_metadata table".into());
    }
    if columns != COLUMNS {
        return Err("gen_metadata's columns are not the known ones".into());
    }
    Ok(())
}

/// The highest `idx` in the file at `path`, -1 when it has no rows; `None` when it cannot be read.
pub(crate) fn max_idx(path: &Path) -> Option<i64> {
    let db = open(path).ok()?;
    check_table(&db).ok()?;
    let max: Option<i64> = db
        .query_row("SELECT MAX(idx) FROM gen_metadata", [], |row| row.get(0))
        .ok()?;
    Some(max.unwrap_or(-1))
}

/// Each row above `baseline`: its `idx` and its decoded `data`, in the order the rows were written (`rowid`, so
/// `idx` order is checked, not imposed). A row whose `idx` is NULL is selected too, and voids the read: it cannot be
/// placed against the baseline. `data` is decoded as it is read, so no row's bytes are kept. One read transaction,
/// so the highest `idx` and the rows come from the same state of the file.
fn new_rows(path: &Path, baseline: i64, through: i64) -> Result<Vec<NewRow>, String> {
    let unreadable = |_| "the conversation file could not be read".to_string();
    let mut db = open(path).map_err(|_| "the conversation file could not be opened".to_string())?;
    let read = db.transaction().map_err(unreadable)?;
    check_table(&read)?;
    let max: Option<i64> = read
        .query_row("SELECT MAX(idx) FROM gen_metadata", [], |row| row.get(0))
        .map_err(unreadable)?;
    if max.unwrap_or(-1) < baseline {
        return Err("the conversation's rows end below the baseline".into());
    }
    let mut statement = read
        .prepare("SELECT idx, data FROM gen_metadata WHERE (idx > ?1 AND idx <= ?2) OR idx IS NULL ORDER BY rowid")
        .map_err(unreadable)?;
    let rows = statement
        .query_map([baseline, through], |row| {
            let idx = row.get::<_, i64>(0)?;
            // `data` that is not a blob does not decode either.
            let data = row.get_ref(1)?.as_blob().map_err(|_| Malformed);
            Ok((idx, data.and_then(decode)))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(unreadable)?;
    Ok(rows)
}

/// A row above the baseline: its `idx` and what its `data` decoded to.
type NewRow = (i64, Result<Row, Malformed>);

/// The counts of a row's usage message, 1.4 (`ModelUsageStats`), by its field numbers.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Counts {
    /// 2, `input_tokens`: cache reads not included.
    input: Option<u64>,
    /// 3, `output_tokens`: thinking included.
    output: Option<u64>,
    /// 4, `cache_write_tokens`.
    cache_write: Option<u64>,
    /// 5, `cache_read_tokens`.
    cache_read: Option<u64>,
    /// 9, `thinking_output_tokens`.
    thinking: Option<u64>,
    /// 10, `response_output_tokens`.
    response: Option<u64>,
}

/// What a row's `data` holds of its usage.
#[derive(Debug, Default, PartialEq, Eq)]
struct Row {
    usage: Counts,
}

/// `data` that is not a well-formed protobuf on the path the reader walks.
#[derive(Debug, PartialEq, Eq)]
struct Malformed;

/// One field's value as the walker sees it: a varint, the bytes of a length-delimited field (never looked into
/// unless it is on the usage path), or a fixed-size value it skipped.
enum Wire<'a> {
    Varint(u64),
    Delimited(&'a [u8]),
    Fixed,
}

/// A protobuf message's fields, one at a time.
struct Fields<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Fields<'a> {
    fn of(bytes: &'a [u8]) -> Fields<'a> {
        Fields { bytes, at: 0 }
    }

    fn varint(&mut self) -> Result<u64, Malformed> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = *self.bytes.get(self.at).ok_or(Malformed)?;
            self.at += 1;
            // The tenth byte holds only the 64th bit.
            if shift == 63 && byte > 1 {
                return Err(Malformed);
            }
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(Malformed)
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], Malformed> {
        let end = self.at.checked_add(len).ok_or(Malformed)?;
        let taken = self.bytes.get(self.at..end).ok_or(Malformed)?;
        self.at = end;
        Ok(taken)
    }

    /// The next field's number and value; `None` at the end. Groups (wire types 3 and 4) are malformed here: no
    /// field on the usage path is one, and a reader cannot skip one without parsing it.
    fn next(&mut self) -> Result<Option<(u64, Wire<'a>)>, Malformed> {
        if self.at == self.bytes.len() {
            return Ok(None);
        }
        let key = self.varint()?;
        let field = key >> 3;
        if field == 0 {
            return Err(Malformed);
        }
        let value = match key & 7 {
            0 => Wire::Varint(self.varint()?),
            1 => {
                self.take(8)?;
                Wire::Fixed
            }
            2 => {
                let len = usize::try_from(self.varint()?).map_err(|_| Malformed)?;
                Wire::Delimited(self.take(len)?)
            }
            5 => {
                self.take(4)?;
                Wire::Fixed
            }
            _ => return Err(Malformed),
        };
        Ok(Some((field, value)))
    }
}

/// Walks `data` into field 1 -> 4 (`chat_model.usage`) only; every other field, `retry_infos` (1.17) included, is
/// skipped by its length. A message on the path met twice merges as protobuf merges it, but a count may appear only
/// once ([`counts`]). A field on the path with another wire type is malformed.
fn decode(data: &[u8]) -> Result<Row, Malformed> {
    let mut row = Row::default();
    let mut top = Fields::of(data);
    while let Some((field, value)) = top.next()? {
        match (field, value) {
            (1, Wire::Delimited(step)) => {
                let mut step = Fields::of(step);
                while let Some((field, value)) = step.next()? {
                    match (field, value) {
                        (4, Wire::Delimited(usage)) => counts(usage, &mut row.usage)?,
                        (4, _) => return Err(Malformed),
                        _ => {}
                    }
                }
            }
            (1, _) => return Err(Malformed),
            _ => {}
        }
    }
    Ok(row)
}

/// The counts of one usage message into `into`, by [`Counts`]' field numbers. A count met twice, in one message or in
/// two copies of 1.4 that protobuf would merge, is malformed: which one holds is not known.
fn counts(message: &[u8], into: &mut Counts) -> Result<(), Malformed> {
    let mut fields = Fields::of(message);
    while let Some((field, value)) = fields.next()? {
        let slot = match field {
            2 => &mut into.input,
            3 => &mut into.output,
            4 => &mut into.cache_write,
            5 => &mut into.cache_read,
            9 => &mut into.thinking,
            10 => &mut into.response,
            _ => continue,
        };
        match value {
            Wire::Varint(count) if slot.is_none() => *slot = Some(count),
            _ => return Err(Malformed),
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "antigravity_usage_tests.rs"]
mod tests;
