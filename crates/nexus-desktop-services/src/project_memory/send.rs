//! Sending the outbox: each claimed operation as its frozen request, and Gateway's answer back to the cache.

use std::io;

use nexus_agent_memory::project::{
    Access, GENERATION_CHANGED, Op, OpKind, Outcome, ProjectCache, Request, SEND_WINDOW_SECS, WRITE_FORBIDDEN,
};
use nexus_client::project_memory::{
    self as routes, GENERATION, IDEMPOTENCY_KEY, REPLAYED, Refusal, ResetReason, Written, if_match, read_written,
    refusal,
};

use super::pass::{Status, convert, refused};
use super::{Call, Gateway, Reply, Verb};

/// The most claims one pass makes: each answer can free the next operation on its note.
const MAX_ROUNDS: usize = 50;

/// Send what the outbox lets go now. None when it is all sent or held; else what stopped it.
pub(super) async fn outbox(
    cache: &mut ProjectCache,
    gateway: &dyn Gateway,
    project: &str,
    now: fn() -> u64,
) -> io::Result<Option<Status>> {
    for _ in 0..MAX_ROUNDS {
        let ops = cache.claim_next()?;
        if ops.is_empty() {
            return Ok(None);
        }
        let local = cache.generation()?;
        for op in ops {
            // The claim checked the send window. A batch goes out one call at a time, so each is checked again: one
            // that aged past it meanwhile is not sent, and the next claim moves it to review.
            if now().saturating_sub(op.created_at) > SEND_WINDOW_SECS {
                continue;
            }
            let Some(request) = &op.request else {
                continue;
            };
            let Ok(reply) = gateway.call(call(project, &op, request)).await else {
                return Ok(Some(Status::Retry));
            };
            if let Some(status) = answered(cache, local, &op, &reply)? {
                return Ok(Some(status));
            }
        }
    }
    Ok(None)
}

fn call(project: &str, op: &Op, request: &Request) -> Call {
    let (verb, path) = match op.kind {
        OpKind::Create => (Verb::Post, routes::notes(project)),
        OpKind::Edit => (Verb::Put, routes::note(project, &op.note_id)),
        OpKind::Delete => (Verb::Delete, routes::note(project, &op.note_id)),
    };
    let mut headers = vec![
        (IDEMPOTENCY_KEY.to_owned(), op.op_id.clone()),
        (GENERATION.to_owned(), request.memory_generation.to_string()),
    ];
    if let Some(revision) = request.if_match {
        headers.push(("if-match".to_owned(), if_match(revision)));
    }
    Call {
        verb,
        path,
        headers,
        body: request.body.clone().map(String::into_bytes),
    }
}

/// Record Gateway's answer to `op`. None: go on sending; else what stops the pass.
fn answered(cache: &mut ProjectCache, local: i64, op: &Op, reply: &Reply) -> io::Result<Option<Status>> {
    if reply.ok() {
        let replayed = reply.header(REPLAYED).is_some_and(|value| value != "false");
        // An answer that does not read is not settled: the retry sends the same request and Gateway replays it.
        let Some(written) = read_written(&reply.body, replayed) else {
            return Ok(Some(Status::Retry));
        };
        let outcome = match written {
            Written::Note(note) => Outcome::Saved {
                revision: note.revision,
                note: Some(Box::new(convert(&*note)?)),
            },
            Written::Deleted(tombstone) => Outcome::Deleted {
                revision: tombstone.revision,
            },
            Written::Replayed(replay) if replay.deleted => Outcome::Deleted {
                revision: replay.revision,
            },
            Written::Replayed(replay) => Outcome::Saved {
                revision: replay.revision,
                note: None,
            },
        };
        cache.settle(local, &op.op_id, outcome)?;
        return Ok(None);
    }
    let code = || reply.body["error"]["code"].as_str().unwrap_or("rejected").to_owned();
    let outcome = match refusal(reply.status, &reply.body) {
        Refusal::VersionMismatch { revision } => Outcome::Conflict {
            revision,
            deleted: false,
        },
        Refusal::NoteDeleted { revision } => Outcome::Conflict {
            revision,
            deleted: true,
        },
        // After a refused edit or delete, "not found" alone means the note is deleted.
        Refusal::NoteNotFound => Outcome::Conflict {
            revision: None,
            deleted: true,
        },
        Refusal::NoteExists { revision, deleted } => Outcome::Exists {
            revision: revision.unwrap_or(1),
            deleted,
        },
        Refusal::GenerationChanged { generation } => {
            // Made for a generation a purge ended: void, never resent. The next pass reads the notes afresh.
            cache.settle(local, &op.op_id, Outcome::Refused(GENERATION_CHANGED.into()))?;
            if let Some(generation) = generation {
                cache.observe_memory_generation(generation)?;
            }
            return Ok(Some(Status::Retry));
        }
        Refusal::WriteForbidden => {
            // Read-only now: this draft and every other waiting one go to review.
            cache.settle(local, &op.op_id, Outcome::Refused(WRITE_FORBIDDEN.into()))?;
            cache.set_access(local, Access::Read)?;
            return Ok(Some(Status::Synced));
        }
        Refusal::ResetRequired(ResetReason::Purged) => {
            cache.reset_after_purge()?;
            return Ok(Some(Status::Retry));
        }
        Refusal::ResetRequired(_) => {
            cache.reset()?;
            return Ok(Some(Status::Retry));
        }
        Refusal::Archived | Refusal::KeyReused => Outcome::Refused(code()),
        Refusal::Other if final_refusal(reply.status) => Outcome::Refused(code()),
        _ => return refused(cache, reply).map(Some),
    };
    cache.settle(local, &op.op_id, outcome)?;
    Ok(None)
}

/// A refusal no resend can change (an invalid note, a request too large). The sign-in (401), a hold (429) and a
/// timeout (408) are not: the same request may pass later.
fn final_refusal(status: u16) -> bool {
    (400..500).contains(&status) && !matches!(status, 401 | 403 | 404 | 408 | 409 | 429)
}
