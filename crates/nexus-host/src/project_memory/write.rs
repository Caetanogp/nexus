//! A cloud session's `remember`, `edit` or `forget` in a synced project, sent to Gateway at once. The tool says a
//! change is saved only after Gateway committed it, and says it was not saved only when Gateway's answer proves that.
//! Any other outcome is unconfirmed: the agent may send the same arguments with the same `operationId`, and the host
//! then sends the same request again, so Gateway replays its first answer instead of applying it twice.
//!
//! The caller holds the project's lock and bounds the whole call.

use nexus_client::project_memory::{Refusal, Written, read_written, refusal};
use serde_json::{Value, json};

use super::answers::{self, failed, unconfirmed};
use super::operations::{Operation, Operations, Stage, kept_arguments};
use super::ports::{Cache, Gateway, Sent};
use super::request::{self, Seen, WriteRequest};
use super::route::{self, State};
use super::sync::{self, Failed};

/// What a write came to.
#[derive(Debug, PartialEq)]
pub(crate) enum Wrote {
    /// The tool's answer.
    Answer(Value),
    /// The pull before it found the project's state changed: [`State::Denied`] (the caller purges and refuses), or
    /// [`State::Off`] or [`State::Absent`] (the caller answers from the write's record, or takes today's path when there
    /// is none: nothing was sent).
    Moved(State),
}

/// Who asks, and where.
pub(crate) struct Call<'a> {
    pub project: &'a str,
    pub thread: &'a str,
    pub tool: &'a str,
    pub arguments: &'a Value,
    pub now_secs: u64,
    /// The session's tools made the `operationId` for this call (the relayed params' `operationNew`). Otherwise the
    /// agent passed it: a retry, which is never rebuilt as a new change when its record is missing.
    pub fresh: bool,
}

pub(crate) async fn write(
    gateway: &dyn Gateway,
    cache: &mut dyn Cache,
    operations: &Operations,
    call: &Call<'_>,
) -> Result<Wrote, Failed> {
    let project = call.project;
    let Some(operation) = call.arguments[nexus_workbench::memory::OPERATION_ID].as_str() else {
        return Ok(answer(failed(REFUSED_NO_ID, project, json!({}))));
    };
    if let Err(message) = request::fresh(operation, call.now_secs) {
        return Ok(answer(failed(&message, project, json!({}))));
    }
    if let Some(record) = operations.get(operation)? {
        if record.thread != call.thread {
            return Ok(answer(failed(answers::NOT_THIS_SESSION, project, json!({}))));
        }
        if !same_change(&record, call.tool, call.arguments) {
            return Ok(answer(failed(answers::OTHER_CHANGE, project, json!({}))));
        }
        if record.stage == Stage::Void {
            return Ok(answer(failed(answers::VOID, project, json!({}))));
        }
        // A pull first, even for a settled write: it checks this machine may still read, and learns the generation,
        // so an answer from before a purge or a lost access is never given again.
        let generation = match pulled(gateway, project, cache, operations).await? {
            Ok(generation) => generation,
            Err(moved) => {
                let unanswered = match record.stage {
                    Stage::Pending => unconfirmed(operation, project),
                    _ => failed(answers::UNCHECKED, project, json!({ "retryable": true })),
                };
                return Ok(moved.unwrap_or(answer(unanswered)));
            }
        };
        // The pull may have voided the record or cleared its text: read it again.
        let Some(record) = operations.get(operation)? else {
            return Ok(answer(failed(answers::GONE, project, json!({}))));
        };
        return match (record.stage, record.request, record.answer) {
            (Stage::Void, ..) => Ok(answer(failed(answers::VOID, project, json!({})))),
            // A refusal is repeated: it claims nothing.
            (Stage::Refused, _, Some(stored)) => Ok(answer(stored)),
            // A write made for an older generation is never sent again. One that committed went with the reset.
            (Stage::Pending, Some(_), _) if record.generation != generation => {
                Ok(answer(failed(answers::VOID, project, json!({}))))
            }
            (Stage::Confirmed, Some(_), _) if record.generation != generation => {
                Ok(answer(failed(answers::GONE, project, json!({}))))
            }
            // "Saved" is never repeated from the record: the same request goes again, and Gateway's replay of it, with
            // this machine's access checked now, is the answer.
            (Stage::Pending | Stage::Confirmed, Some(request), _) => {
                send(gateway, cache, operations, call, operation, &request, true).await
            }
            // Its text went with a delete or a purge.
            _ => Ok(answer(failed(answers::GONE, project, json!({})))),
        };
    }
    if !call.fresh {
        // A retry of a change this machine has no record of: its first send's destination and generation are unknown.
        return Ok(answer(failed(answers::NO_RECORD, project, json!({}))));
    }
    // The version an edit or a delete passed is checked before anything is read: the pull, then the cached note.
    let binding = cache.instance()?;
    let read_at = match request::checked_version(call.tool, call.arguments, &binding) {
        Err(message) => return Ok(answer(failed(&message, project, json!({})))),
        Ok(version) => version.map(|(read_at, _)| read_at),
    };
    // A version from before a generation Gateway already named is refused before the pull reads anything.
    if read_at.is_some_and(|read_at| {
        operations
            .generation()
            .ok()
            .flatten()
            .is_some_and(|known| read_at < known)
    }) {
        return Ok(answer(failed(request::OLD_VERSION, project, json!({}))));
    }
    let generation = match pulled(gateway, project, cache, operations).await? {
        Ok(generation) => generation,
        // Nothing was recorded or sent: a new call is a new change.
        Err(moved) => {
            return Ok(
                moved.unwrap_or_else(|| answer(failed(answers::UNREACHABLE, project, json!({ "retryable": true }))))
            );
        }
    };
    // A reset this pull learned makes the version old too: refused before the cached note is read.
    if read_at.is_some_and(|read_at| read_at != generation) {
        return Ok(answer(failed(request::OLD_VERSION, project, json!({}))));
    }
    let seen = seen(cache, call.arguments)?;
    let request = match request::derive(call.tool, call.arguments, project, generation, seen.as_ref(), &binding) {
        Ok(request) => request,
        Err(message) => return Ok(answer(failed(&message, project, json!({})))),
    };
    operations.begin(operation, call.thread, call.arguments, &request, call.now_secs)?;
    send(gateway, cache, operations, call, operation, &request, false).await
}

const REFUSED_NO_ID: &str = "This change has no operation id.";

fn answer(value: Value) -> Wrote {
    Wrote::Answer(value)
}

/// A retry names the change its operation recorded: the same tool and the same arguments. A record whose text went
/// cannot be compared; its answer then says only that the change is gone.
pub(crate) fn same_change(record: &Operation, tool: &str, arguments: &Value) -> bool {
    let same_tool = record
        .request
        .as_ref()
        .is_none_or(|request| request::method_of(tool) == Some(request.method.as_str()));
    let same_arguments = record
        .arguments
        .as_ref()
        .is_none_or(|recorded| *recorded == kept_arguments(request::method_of(tool), arguments));
    same_tool && same_arguments
}

/// A pull before a write. `Ok(Err(Some(..)))`: the project moved; `Ok(Err(None))`: no answer. Every older record is
/// void after it.
async fn pulled(
    gateway: &dyn Gateway,
    project: &str,
    cache: &mut dyn Cache,
    operations: &Operations,
) -> Result<Result<u64, Option<Wrote>>, Failed> {
    match sync::pull(gateway, project, cache, operations).await {
        Ok(generation) => {
            operations.void_before(generation)?;
            Ok(Ok(generation))
        }
        // The caller decides from the record: a write sent before may have committed, so "off" proves nothing.
        Err(Failed::Moved(moved)) => Ok(Err(Some(Wrote::Moved(moved)))),
        Err(Failed::Unanswered(_)) => Ok(Err(None)),
        Err(local @ Failed::Local(_)) => Err(local),
    }
}

/// What the session read of the note an edit names.
fn seen(cache: &dyn Cache, arguments: &Value) -> Result<Option<Seen>, Failed> {
    let Some(id) = arguments["id"].as_str() else {
        return Ok(None);
    };
    Ok(cache.notes()?.into_iter().find(|note| note.id == id).map(|note| Seen {
        title: note.title,
        tags: note.tags,
    }))
}

async fn send(
    gateway: &dyn Gateway,
    cache: &mut dyn Cache,
    operations: &Operations,
    call: &Call<'_>,
    operation: &str,
    request: &WriteRequest,
    retry: bool,
) -> Result<Wrote, Failed> {
    let project = call.project;
    // Read before the send: a version names the cache it came from, so with none known the answer gives no version.
    let binding = cache.instance().ok();
    // A version needs the revision too: a refusal that left it out gets none either.
    let saved = |id: &str, revision: Option<i64>| {
        let mut saved = json!({ "message": answers::SAVED, "id": id });
        match (&binding, revision) {
            (Some(binding), Some(revision)) => {
                saved["version"] = request::version(request.generation, revision, binding, id).into();
            }
            _ => saved["versionUnknown"] = answers::RECALL_FOR_VERSION.into(),
        }
        saved
    };
    let sent: Sent = gateway.write(request).await;
    let Ok(reply) = sent else {
        return Ok(answer(unconfirmed(operation, project)));
    };
    if reply.ok() {
        let written = read_written(&reply.body, reply.replayed)
            .filter(|written| complete(written, &reply.body) && answers_request(written, request, project));
        let saved = match written {
            Some(Written::Note(note)) => saved(&note.id, Some(note.revision)),
            Some(Written::Deleted(tombstone)) => {
                json!({ "message": answers::DELETED, "id": tombstone.id, "revision": tombstone.revision })
            }
            Some(Written::Replayed(replay)) if replay.deleted => {
                json!({ "message": answers::DELETED, "id": replay.id, "revision": replay.revision })
            }
            Some(Written::Replayed(replay)) => saved(&replay.id, Some(replay.revision)),
            // A success the host cannot read, or one of another change, proves nothing it can repeat: the retry gets
            // Gateway's replay.
            None => {
                eprintln!("project memory: {project}: a write's success did not match its request");
                return Ok(answer(unconfirmed(operation, project)));
            }
        };
        return confirmed(operations, operation, project, saved);
    }
    // A failure of the server or the network path: the write may have committed, and a retry with its key is safe.
    if matches!(reply.status, 408 | 425 | 429) || reply.status >= 500 {
        return Ok(answer(unconfirmed(operation, project)));
    }
    let settled = |message: &str| -> Result<Wrote, Failed> {
        let value = failed(message, project, json!({}));
        operations.settle(operation, Stage::Refused, &value)?;
        Ok(answer(value))
    };
    match route::state(reply.status, reply.code()) {
        // A first send proves the change was not made. A retry's first send may have committed before memory went off.
        State::Absent | State::Off if retry => return Ok(answer(failed(answers::UNKNOWN_NOW, project, json!({})))),
        State::Absent | State::Off => return settled(answers::OFF),
        State::Denied => return Ok(Wrote::Moved(State::Denied)),
        State::Synced | State::Unknown => {}
    }
    let refused = refusal(reply.status, &reply.body);
    if retry && !settles_a_retry(&refused) {
        // Gateway checks access and the project before it replays: this refusal says nothing of the first send.
        return Ok(answer(failed(answers::UNKNOWN_NOW, project, json!({}))));
    }
    match refused {
        // The note's ID exists, but nothing says this operation made it: only Gateway's replay of this key does. A
        // first send is refused; a retry's outcome stays unknown, and its next try may get the replay.
        Refusal::NoteExists { deleted: false, .. } if retry => {
            Ok(answer(failed(answers::UNKNOWN_NOW, project, json!({}))))
        }
        Refusal::NoteExists { deleted: false, .. } => settled(answers::NOTE_EXISTS),
        // A retry may meet its own earlier commit, deleted since: that settles nothing about this one.
        Refusal::NoteExists { deleted: true, .. } | Refusal::NoteDeleted { .. } | Refusal::NoteNotFound if retry => {
            settled(answers::GONE)
        }
        Refusal::NoteExists { .. } | Refusal::NoteDeleted { .. } | Refusal::NoteNotFound => settled(answers::NOTE_GONE),
        // A same-key resend replays and never gets 412: a 412 says the first send did not commit, and the note is live
        // at another revision.
        Refusal::VersionMismatch { .. } => settled(answers::CHANGED),
        Refusal::GenerationChanged { generation } => {
            // The project's notes were reset: this write and every older one are void, never sent again.
            let newer = generation
                .and_then(|generation| u64::try_from(generation).ok())
                .unwrap_or(request.generation + 1);
            let newer = newer.max(request.generation + 1);
            operations.void_before(newer)?;
            // The old generation's notes leave the cache now; the caller's next pull reads the new ones.
            cache.observe_generation(newer)?;
            // A retry's first send may have committed before the reset; a first send was refused.
            let message = if retry { answers::VOID } else { answers::RESET };
            Ok(answer(failed(message, project, json!({}))))
        }
        Refusal::WriteForbidden => settled(answers::READ_ONLY),
        Refusal::Archived => settled(answers::ARCHIVED),
        Refusal::KeyReused => settled(answers::REFUSED),
        Refusal::Other if matches!(reply.status, 400 | 413 | 422) => settled(answers::REFUSED),
        // A failure of the server, the sign-in or the network path: it may have committed.
        _ => Ok(answer(unconfirmed(operation, project))),
    }
}

/// Whether a success carries every field the contract gives it. The shared reader fills a replay's missing `deleted`
/// and `projectId` with defaults, so they are checked on the body.
fn complete(written: &Written, body: &Value) -> bool {
    match written {
        Written::Replayed(_) => body["deleted"].is_boolean() && body["projectId"].is_string(),
        Written::Note(_) | Written::Deleted(_) => body["projectId"].is_string(),
    }
}

/// Whether Gateway's success answers `request`: the same note in this project (the contract names it in every
/// answer), written as asked (a delete for a delete, a note for a create or an edit), at the revision the contract
/// gives this change: 1 for a create, one more than the revision it named for an edit or a delete.
fn answers_request(written: &Written, request: &WriteRequest, project: &str) -> bool {
    let deleting = request.method == "DELETE";
    let assigned = request.if_match.unwrap_or(0) + 1;
    let ours = |id: &str, project_id: &str, revision: i64| {
        id == request.note
            && project_id == project
            && u64::try_from(revision).is_ok_and(|revision| revision == assigned)
    };
    match written {
        Written::Note(note) => !deleting && ours(&note.id, &note.project_id, note.revision),
        Written::Deleted(tombstone) => deleting && ours(&tombstone.id, &tombstone.project_id, tombstone.revision),
        Written::Replayed(replay) => {
            replay.deleted == deleting && ours(&replay.id, &replay.project_id, replay.revision)
        }
    }
}

/// The refusals that settle a retry: they speak of the note, or of the first send's own commit.
fn settles_a_retry(refused: &Refusal) -> bool {
    matches!(
        refused,
        Refusal::NoteExists { .. }
            | Refusal::NoteDeleted { .. }
            | Refusal::NoteNotFound
            | Refusal::VersionMismatch { .. }
            | Refusal::GenerationChanged { .. }
    )
}

/// Gateway committed the write: record its answer. The caller pulls after it, so the next recall shows it.
fn confirmed(operations: &Operations, operation: &str, project: &str, saved: Value) -> Result<Wrote, Failed> {
    let value = answers::done(saved, project);
    operations.settle(operation, Stage::Confirmed, &value)?;
    Ok(answer(value))
}

#[cfg(test)]
#[path = "write_tests.rs"]
mod tests;
