//! One sync pass: the project's memory state, then its notes, then the outbox.

use std::io;

use nexus_agent_memory::project::{Access, Change, NextRead, ProjectCache, ProjectNote, is_stale};
use nexus_client::project_memory::{
    self as routes, ChangesPage, PAGE_LIMIT, Refusal, ResetReason, SnapshotPage, read_state, refusal,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{Call, Gateway, Reply, Verb, send};

/// What a pass found, for the engine's next wait and for the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Caught up, and every queued edit Gateway could take was sent.
    Synced,
    /// Gateway does not serve project memory (an older Gateway, or the feature is off there): hide it. The cache and
    /// outbox stay as they are.
    NotOn,
    /// The project's memory is switched off: nothing shows, and the outbox waits.
    Off,
    /// The person can't read the project's notes, or the project is gone for them: the notes left this computer, and
    /// the outbox is held.
    NoAccess,
    /// No answer, or one worth asking again (the sign-in, a server failure, an unreadable page).
    Retry,
}

/// The most pages one pass reads, so a feed that never ends can't hold it.
const MAX_PAGES: usize = 200;

/// Run one pass for project `project` on `cache`. `now` is the clock the outbox's send window is checked with.
pub async fn sync_once(
    cache: &mut ProjectCache,
    gateway: &dyn Gateway,
    project: &str,
    now: fn() -> u64,
) -> io::Result<Status> {
    match run(cache, gateway, project, now).await {
        // A reset, purge or removal moved the cache under this pass: the next pass starts from what it is now.
        Err(error) if is_stale(&error) => Ok(Status::Retry),
        other => other,
    }
}

async fn run(cache: &mut ProjectCache, gateway: &dyn Gateway, project: &str, now: fn() -> u64) -> io::Result<Status> {
    let Some(reply) = get(gateway, routes::memory(project)).await else {
        return Ok(Status::Retry);
    };
    if !reply.ok() {
        return refused(cache, &reply);
    }
    // A state is read strictly before it changes anything: one that doesn't say whether memory is on, or on with no
    // access booleans, is asked again (a lenient read gives false, which would read as off or as no access).
    let Some(enabled) = reply.body.get("enabled").and_then(serde_json::Value::as_bool) else {
        return Ok(Status::Retry);
    };
    let checked = strict_access(&reply.body);
    if enabled && checked.is_none() {
        return Ok(Status::Retry);
    }
    let state = read_state(&reply.body);
    // A purge moves the generation even while memory is off, so it is applied before anything else: the notes'
    // text leaves this computer now, even if no snapshot ever succeeds after it.
    if state.generation > 0 {
        cache.observe_memory_generation(state.generation)?;
    }
    if !enabled {
        // No synced notes here to pause: a revocation dropped them, or none ever synced. That stands until Gateway
        // gives access again; an off mark would tell sessions the notes are only paused.
        if !cache.finished_a_sync()? {
            return Ok(Status::NoAccess);
        }
        // Access goes first, so no session queues an edit while the purge probe runs. Sessions say memory is off.
        let local = cache.generation()?;
        cache.set_memory_off(local)?;
        return probe_purge(cache, gateway, project).await;
    }
    let (read, write) = checked.map_or((false, false), |(_, read, write)| (read, write));
    let access = match (read, write) {
        (_, true) => Access::Write,
        (true, false) => Access::Read,
        (false, false) => {
            cache.purge_notes()?;
            return Ok(Status::NoAccess);
        }
    };
    let local = cache.generation()?;
    cache.set_access(local, access)?;
    if let Some(status) = pull(cache, gateway, project).await? {
        return Ok(status);
    }
    if access == Access::Write
        && let Some(status) = send::outbox(cache, gateway, project, now).await?
    {
        return Ok(status);
    }
    Ok(Status::Synced)
}

/// Memory is off: ask the old cursor whether Gateway still reports a purge (410 `purged`), or that the person lost
/// read access or the project (403, 404), and act on it before pausing. A lost access ends the off mark: the notes
/// leave this computer, as on any revocation (`refused`).
async fn probe_purge(cache: &mut ProjectCache, gateway: &dyn Gateway, project: &str) -> io::Result<Status> {
    let Some(cursor) = cache.cursor()? else {
        return Ok(Status::Off);
    };
    let Some(reply) = get(gateway, routes::changes(project, &cursor, Some(1))).await else {
        return Ok(Status::Off);
    };
    if reply.ok() {
        return Ok(Status::Off);
    }
    match refusal(reply.status, &reply.body) {
        Refusal::ResetRequired(ResetReason::Purged) => cache.reset_after_purge().map(drop)?,
        Refusal::ReadForbidden | Refusal::ProjectGone => {
            let local = cache.generation()?;
            cache.set_access(local, Access::None)?;
            return refused(cache, &reply);
        }
        _ => {}
    }
    Ok(Status::Off)
}

/// Read until caught up. None when caught up; else what stopped it.
async fn pull(cache: &mut ProjectCache, gateway: &dyn Gateway, project: &str) -> io::Result<Option<Status>> {
    let mut page_token: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let local = cache.generation()?;
        let read = cache.next_read()?;
        let path = match &read {
            NextRead::Snapshot => routes::snapshot(project, Some(PAGE_LIMIT), page_token.as_deref()),
            NextRead::CatchUp(cursor) | NextRead::Changes(cursor) => routes::changes(project, cursor, Some(PAGE_LIMIT)),
        };
        let Some(reply) = get(gateway, path).await else {
            return Ok(Some(Status::Retry));
        };
        if !reply.ok() {
            match refusal(reply.status, &reply.body) {
                Refusal::ResetRequired(ResetReason::Purged) => cache.reset_after_purge().map(drop)?,
                // An expired snapshot page token starts the snapshot over; an expired cursor reads a new one.
                Refusal::ResetRequired(_) if read != NextRead::Snapshot => cache.reset()?,
                Refusal::ResetRequired(_) => {}
                _ => return refused(cache, &reply).map(Some),
            }
            page_token = None;
            continue;
        }
        match read {
            NextRead::Snapshot => {
                let Some(page) = parse::<SnapshotPage>(reply) else {
                    return Ok(Some(Status::Retry));
                };
                match generation_moved(cache, page.generation)? {
                    Some(true) => {
                        page_token = None;
                        continue;
                    }
                    Some(false) => {}
                    None => return Ok(Some(Status::Retry)),
                }
                let last = page.next_page_token.is_none();
                let notes: Vec<ProjectNote> = convert(&page.notes)?;
                cache.apply_snapshot_page(local, &notes, &page.cursor, page_token.is_none(), last)?;
                page_token = page.next_page_token;
            }
            NextRead::CatchUp(ref from) | NextRead::Changes(ref from) => {
                let catching_up = matches!(read, NextRead::CatchUp(_));
                let Some(page) = parse::<ChangesPage>(reply) else {
                    return Ok(Some(Status::Retry));
                };
                match generation_moved(cache, page.generation)? {
                    Some(true) => continue,
                    Some(false) => {}
                    None => return Ok(Some(Status::Retry)),
                }
                let changes: Vec<Change> = convert(&page.changes)?;
                cache.apply_changes(local, from, &changes, &page.cursor)?;
                if !page.has_more {
                    if catching_up {
                        cache.finish_catch_up(local)?;
                    }
                    return Ok(None);
                }
            }
        }
    }
    Ok(Some(Status::Retry))
}

/// A page names its memory generation. A newer one than known means a purge: the cache starts over (Some(true)). An
/// older one is from a Gateway copy behind the others: the pass stops (None).
fn generation_moved(cache: &mut ProjectCache, generation: i64) -> io::Result<Option<bool>> {
    if cache.memory_generation()?.is_some_and(|known| generation < known) {
        return Ok(None);
    }
    let before = cache.generation()?;
    cache.observe_memory_generation(generation)?;
    Ok(Some(cache.generation()? != before))
}

/// What a removed project's own state route said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    /// Gone or unreadable for this sign-in: the notes left this computer.
    Confirmed,
    /// Still there for this sign-in (readable, or its memory is off or not served): nothing changed.
    Present,
    /// No answer, a failure, or a state that doesn't read: nothing changed, ask again later.
    Unsure,
}

/// A synced project left the app's list. Its notes leave this computer only when its own state route confirms it
/// is gone or unreadable: a refusal that says so, or a whole state with memory on and neither read nor write. The
/// outbox stays either way.
pub async fn confirm_removed(cache: &mut ProjectCache, gateway: &dyn Gateway, project: &str) -> io::Result<Removal> {
    let Some(reply) = get(gateway, routes::memory(project)).await else {
        return Ok(Removal::Unsure);
    };
    let revoked = if reply.ok() {
        match strict_access(&reply.body) {
            None => return Ok(Removal::Unsure),
            Some((enabled, read, write)) => enabled && !read && !write,
        }
    } else {
        match refusal(reply.status, &reply.body) {
            Refusal::ReadForbidden | Refusal::ProjectGone => true,
            Refusal::NotOn | Refusal::MemoryOff => false,
            _ => return Ok(Removal::Unsure),
        }
    };
    if !revoked {
        return Ok(Removal::Present);
    }
    let local = cache.generation()?;
    cache.set_access(local, Access::None)?;
    cache.purge_notes()?;
    Ok(Removal::Confirmed)
}

/// `enabled`, `access.read` and `access.write` of a state answer, only when all three are there as booleans: the
/// lenient [`read_state`] reads anything else as no access, which is no proof of removal.
fn strict_access(body: &serde_json::Value) -> Option<(bool, bool, bool)> {
    let access = body.get("access")?;
    Some((
        body.get("enabled")?.as_bool()?,
        access.get("read")?.as_bool()?,
        access.get("write")?.as_bool()?,
    ))
}

/// A refused read or write that stops the pass.
pub(super) fn refused(cache: &mut ProjectCache, reply: &Reply) -> io::Result<Status> {
    Ok(match refusal(reply.status, &reply.body) {
        // Gateway doesn't serve project memory (an older one, or the pilot is off): nothing shows and nothing is
        // queued, and the cache and the outbox stay for when it does.
        Refusal::NotOn => {
            let local = cache.generation()?;
            cache.set_access(local, Access::None)?;
            Status::NotOn
        }
        Refusal::ReadForbidden | Refusal::ProjectGone => {
            cache.purge_notes()?;
            Status::NoAccess
        }
        // As in a state that says off: with no synced notes here (a revocation dropped them), the revocation stands.
        Refusal::MemoryOff if !cache.finished_a_sync()? => Status::NoAccess,
        Refusal::MemoryOff => {
            let local = cache.generation()?;
            cache.set_memory_off(local)?;
            Status::Off
        }
        _ => Status::Retry,
    })
}

async fn get(gateway: &dyn Gateway, path: String) -> Option<Reply> {
    let call = Call {
        verb: Verb::Get,
        path,
        headers: Vec::new(),
        body: None,
    };
    gateway.call(call).await.ok()
}

/// A page read strictly: one the cache can't read is not stored, so no change is skipped for good.
fn parse<T: DeserializeOwned>(reply: Reply) -> Option<T> {
    serde_json::from_value(reply.body).ok()
}

/// Gateway's shapes as the cache's: the same JSON.
pub(super) fn convert<T: Serialize, U: DeserializeOwned>(value: &T) -> io::Result<U> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}
