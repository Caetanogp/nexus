//! One pull of the project's notes into the machine's cache: the changes after the stored cursor, or a whole snapshot
//! when there is none or Gateway asks for a reset. The caller holds the project's lock, so a pull and a read never see
//! each other's half.
//!
//! A snapshot's pages and the changes after it are staged in memory and published in one cache transaction. Before any
//! publish, the operation records lose the text of every note the pull removes (D67), so deleted text leaves this
//! machine even if the host stops in between. Pages read strictly: a change the host could not read would be lost for
//! good once the cursor moved past it, so such a page stops the pull.

use std::collections::BTreeSet;

use nexus_client::project_memory::{Change, ChangesPage, Note, SnapshotPage};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::operations::Operations;
use super::ports::{Cache, Gateway, Reply, Sent};
use super::route::{self, State};

/// The most pages one pull reads before it gives up: a guard against a server that never says it is done.
const MOST_PAGES: usize = 1_000;

/// Why a pull did not complete. The text names no note and no body: it may reach the host's log.
#[derive(Debug, PartialEq)]
pub(crate) enum Failed {
    /// No answer, or one that settles nothing: try again later.
    Unanswered(String),
    /// Gateway's answer changed the project's state: [`State::Denied`], [`State::Off`] or [`State::Absent`].
    Moved(State),
    /// The machine's own cache or records failed.
    Local(String),
}

impl From<std::io::Error> for Failed {
    fn from(error: std::io::Error) -> Self {
        Self::Local(error.to_string())
    }
}

impl From<rusqlite::Error> for Failed {
    fn from(error: rusqlite::Error) -> Self {
        Self::Local(error.to_string())
    }
}

/// The body of a successful answer; anything else as a [`Failed`], or `Ok(None)` for a reset.
fn body(sent: Sent) -> Result<Option<Value>, Failed> {
    let reply: Reply = sent.map_err(Failed::Unanswered)?;
    if reply.ok() {
        return Ok(Some(reply.body));
    }
    if reply.status == 410 && reply.code() == Some("memory_reset_required") {
        return Ok(None);
    }
    if let Some(denied) = route::denied(reply.status, reply.code()) {
        return Err(Failed::Moved(denied));
    }
    match route::state(reply.status, reply.code()) {
        moved @ (State::Off | State::Absent) => Err(Failed::Moved(moved)),
        _ => Err(Failed::Unanswered(format!("Gateway answered {}", reply.status))),
    }
}

/// A page, read strictly. Serde's own message is dropped: it can quote the text it failed on.
fn page<T: DeserializeOwned>(sent: Sent) -> Result<Option<T>, Failed> {
    let Some(body) = body(sent)? else {
        return Ok(None);
    };
    serde_json::from_value(body)
        .map(Some)
        .map_err(|_| Failed::Unanswered("a page Gateway sent did not read".into()))
}

/// Pulls the project's notes into `cache`. Answers the memory generation Gateway reported.
///
/// Each page of changes is applied as soon as it is read, its deletions' recorded text first: a later page that fails
/// keeps what the earlier ones took off the machine, and the cursor stays at the last page applied.
pub(crate) async fn pull(
    gateway: &dyn Gateway,
    project: &str,
    cache: &mut dyn Cache,
    operations: &Operations,
) -> Result<u64, Failed> {
    let fence = cache.fence()?;
    let Some(mut cursor) = cache.cursor()? else {
        return snapshot(gateway, project, cache, operations).await;
    };
    for _ in 0..MOST_PAGES {
        let Some(answer) = page::<ChangesPage>(gateway.changes(project, &cursor).await)? else {
            // A reset: the held notes may be ones Gateway purged, so they go now, before the snapshot is read. So does
            // every recorded write's text, first: a crash in between leaves less text, never more.
            operations.purge_text()?;
            cache.reset()?;
            return snapshot(gateway, project, cache, operations).await;
        };
        let generation = generation(answer.generation)?;
        operations.forget_notes(deleted(&answer.changes).iter().map(String::as_str))?;
        cache.apply_changes(fence, &cursor, &answer.changes, &answer.cursor)?;
        cursor = answer.cursor;
        if !answer.has_more {
            return Ok(generation);
        }
    }
    Err(Failed::Unanswered("the changes did not end".into()))
}

/// The IDs `changes` delete.
fn deleted(changes: &[Change]) -> Vec<String> {
    changes
        .iter()
        .filter_map(|change| match change {
            Change::Delete { tombstone } => Some(tombstone.id.clone()),
            Change::Upsert { .. } => None,
        })
        .collect()
}

/// The changes after a snapshot's cursor, read until Gateway says there are no more, applied with the snapshot.
struct CaughtUp {
    changes: Vec<Change>,
    cursor: String,
    generation: u64,
}

fn generation(value: i64) -> Result<u64, Failed> {
    u64::try_from(value).map_err(|_| Failed::Unanswered("a page Gateway sent did not read".into()))
}

/// None: Gateway asks for a fresh snapshot. The cache gets the changes only with the snapshot, but each page's
/// deletions leave the operation records as it is read: a later page that fails keeps their text off the machine.
async fn changes_after(
    gateway: &dyn Gateway,
    project: &str,
    cursor: &str,
    operations: &Operations,
) -> Result<Option<CaughtUp>, Failed> {
    let mut caught_up = CaughtUp {
        changes: Vec::new(),
        cursor: cursor.to_string(),
        generation: 0,
    };
    for _ in 0..MOST_PAGES {
        let Some(answer) = page::<ChangesPage>(gateway.changes(project, &caught_up.cursor).await)? else {
            return Ok(None);
        };
        caught_up.cursor = answer.cursor;
        caught_up.generation = generation(answer.generation)?;
        operations.forget_notes(deleted(&answer.changes).iter().map(String::as_str))?;
        caught_up.changes.extend(answer.changes);
        if !answer.has_more {
            return Ok(Some(caught_up));
        }
    }
    Err(Failed::Unanswered("the changes did not end".into()))
}

async fn snapshot(
    gateway: &dyn Gateway,
    project: &str,
    cache: &mut dyn Cache,
    operations: &Operations,
) -> Result<u64, Failed> {
    let fence = cache.fence()?;
    let (mut notes, mut cursor, mut token) = (Vec::<Note>::new(), None::<String>, None::<String>);
    let mut done = false;
    for _ in 0..MOST_PAGES {
        let Some(answer) = page::<SnapshotPage>(gateway.snapshot(project, token.as_deref()).await)? else {
            // A page token too old: the next pull starts over.
            return Err(Failed::Unanswered("the snapshot expired while it was read".into()));
        };
        // Every page names the same cursor: the view the first page read.
        cursor.get_or_insert(answer.cursor);
        notes.extend(answer.notes);
        token = answer.next_page_token;
        if token.is_none() {
            done = true;
            break;
        }
    }
    let cursor = cursor
        .filter(|_| done)
        .ok_or_else(|| Failed::Unanswered("the snapshot did not end".into()))?;
    // Then the changes since that view, before anything is shown.
    let caught_up = changes_after(gateway, project, &cursor, operations)
        .await?
        .ok_or_else(|| Failed::Unanswered("the snapshot was reset while it was read".into()))?;
    let deleted: BTreeSet<String> = deleted(&caught_up.changes).into_iter().collect();
    let mut live: BTreeSet<String> = notes.iter().map(|note| note.id.clone()).collect();
    for change in &caught_up.changes {
        if let Change::Upsert { note } = change {
            live.insert(note.id.clone());
        }
    }
    live.retain(|id| !deleted.contains(id));
    operations.keep_only(live.iter().map(String::as_str))?;
    cache.apply_snapshot_then_changes(fence, &notes, &caught_up.changes, &caught_up.cursor)?;
    Ok(caught_up.generation)
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
