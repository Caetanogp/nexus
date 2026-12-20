//! Gateway's project memory routes: notes shared by everyone in a project, synced through a snapshot and a change
//! feed. Each path is named once here, with its request and answer shapes and its error codes, as Gateway's contract
//! (`docs/project-memory.md` in the Gateway) defines them. The caller sends each call with its own transport.
//!
//! Every write sends [`IDEMPOTENCY_KEY`] and [`GENERATION`]. An edit or delete of a note also sends `If-Match` with
//! the revision its caller saw ([`if_match`]): the caller sets it, so the client's own `ETag` memory never picks one.
//!
//! The memory state reads leniently: an older or newer Gateway shows memory as off, never as a failure. Snapshot and
//! change pages read strictly: a cache that skipped a change it could not read would lose it for good, so such a page
//! is an error and the sync stops before it stores the cursor.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::lenient::objects;
use crate::url::{search, segment};

/// The header that names a write, so a resend replays its first answer. Gateway keeps it 30 days.
pub const IDEMPOTENCY_KEY: &str = "Idempotency-Key";

/// The header that names the memory generation a note write was made for. Gateway refuses a write for another one.
pub const GENERATION: &str = "Nexus-Memory-Generation";

/// The answer header that marks a replay of an earlier write's answer.
pub const REPLAYED: &str = "Idempotent-Replayed";

/// The most a snapshot or change page holds.
pub const PAGE_LIMIT: u32 = 500;

/// `GET`: the switch, the generation and what the caller may do ([`MemoryState`]). `PUT` a [`SetMemoryRequest`] with
/// `If-Match` (a project admin). `DELETE` with `If-Match`: purge every note, once memory is off ([`Purged`]).
pub fn memory(project_id: &str) -> String {
    format!("{}/memory", crate::projects::one(project_id))
}

/// `GET`: one page of the current notes ([`SnapshotPage`]). The first page has no token.
pub fn snapshot(project_id: &str, limit: Option<u32>, page_token: Option<&str>) -> String {
    format!(
        "{}/snapshot{}",
        memory(project_id),
        search(&[
            ("limit", limit.map(|limit| limit.to_string())),
            ("pageToken", page_token.map(str::to_owned)),
        ])
    )
}

/// `GET`: the changes after `cursor` ([`ChangesPage`]).
pub fn changes(project_id: &str, cursor: &str, limit: Option<u32>) -> String {
    format!(
        "{}/changes{}",
        memory(project_id),
        search(&[
            ("cursor", Some(cursor.to_owned())),
            ("limit", limit.map(|limit| limit.to_string())),
        ])
    )
}

/// `POST` a [`CreateNoteRequest`]: answered 201 with the [`Note`] at revision 1.
pub fn notes(project_id: &str) -> String {
    format!("{}/notes", memory(project_id))
}

/// `GET`: one live [`Note`], with its `ETag`. `PUT` an [`EditNoteRequest`] with `If-Match`: answered with the new
/// [`Note`]. `DELETE` with `If-Match`: answered with the [`Tombstone`]. An edit never creates a note.
pub fn note(project_id: &str, note_id: &str) -> String {
    format!("{}/{}", notes(project_id), segment(note_id))
}

/// `POST` a [`SearchRequest`]: answered with a [`SearchAnswer`]. A `POST`, so the query stays out of URLs and logs.
pub fn search_notes(project_id: &str) -> String {
    format!("{}/search", memory(project_id))
}

/// `GET`: server-sent wake signals (`ready`, `changed`, `resync`). A hint only: pull changes after each.
pub fn events(project_id: &str) -> String {
    format!("{}/events", memory(project_id))
}

/// `GET`: the bots' grants on the project ([`GrantList`]). A project admin.
pub fn grants(project_id: &str) -> String {
    format!("{}/grants", memory(project_id))
}

/// `PUT` a [`SetGrantRequest`]: answered with the [`BotGrant`]. `DELETE`: remove the grant (204).
pub fn grant(project_id: &str, bot_id: &str) -> String {
    format!("{}/{}", grants(project_id), segment(bot_id))
}

/// The `If-Match` value for a note seen at `revision`: a strong tag, `"3"`.
pub fn if_match(revision: i64) -> String {
    format!("\"{revision}\"")
}

/// The revision an `ETag` names, weak or strong. None when it is not a revision.
pub fn revision_of(etag: &str) -> Option<i64> {
    etag.trim().trim_start_matches("W/").trim_matches('"').parse().ok()
}

/// Who made or deleted a note. Gateway sets it; a client never sends it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Provenance {
    /// `human`, `session`, `bot` or `imported`.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_source: Option<String>,
}

/// A live note. `revision` always belongs to the body it comes with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    #[serde(default)]
    pub project_id: String,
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

/// What a delete keeps: the ID and the final revision. No text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tombstone {
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    pub revision: i64,
    #[serde(default)]
    pub deleted_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_by: Option<Provenance>,
}

/// One entry of the change feed. Apply it only when its revision is higher than the one held.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Change {
    Upsert { note: Box<Note> },
    Delete { tombstone: Box<Tombstone> },
}

/// What the caller may do with the project's notes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MemoryAccess {
    pub read: bool,
    pub write: bool,
    pub admin: bool,
}

/// `GET` and `PUT /v1/projects/{id}/memory`. `version` is also the `ETag` of the switch and of the purge.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MemoryState {
    pub project_id: String,
    pub enabled: bool,
    pub member_write: bool,
    pub generation: i64,
    pub version: i64,
    pub access: MemoryAccess,
    /// `human`, `session` or `bot`.
    pub caller: String,
}

/// Read `GET /v1/projects/{id}/memory`. Anything that does not read is memory off, with no access.
pub fn read_state(answer: &Value) -> MemoryState {
    crate::lenient::read(answer)
}

/// `PUT /v1/projects/{id}/memory`. A `memberWrite` left None keeps its value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetMemoryRequest {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub member_write: Option<bool>,
}

/// `DELETE /v1/projects/{id}/memory`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Purged {
    pub purged: u64,
    pub generation: i64,
    pub version: i64,
}

/// `GET /v1/projects/{id}/memory/snapshot`. Every page carries the same cursor. Stage the pages, then read changes
/// from the cursor into the same stage until `hasMore` is false, and only then swap the stage in.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotPage {
    pub notes: Vec<Note>,
    pub generation: i64,
    pub cursor: String,
    #[serde(default)]
    pub next_page_token: Option<String>,
}

/// `GET /v1/projects/{id}/memory/changes`. Store the applied changes and `cursor` in one transaction.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangesPage {
    pub changes: Vec<Change>,
    pub generation: i64,
    pub cursor: String,
    pub has_more: bool,
}

/// `POST /v1/projects/{id}/memory/notes`. Use a stable ID, so a retried create makes no second note.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateNoteRequest {
    pub id: String,
    pub title: String,
    pub body: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The stable source ID of an imported note. Only a person may send it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_source: Option<String>,
}

/// `PUT /v1/projects/{id}/memory/notes/{noteId}`: the note's whole new text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditNoteRequest {
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
}

/// A replayed write's answer: Gateway keeps no text in a receipt, so it names the note and its revision only. The
/// caller already holds what it sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Replay {
    pub id: String,
    pub project_id: String,
    pub revision: i64,
    pub deleted: bool,
}

/// What a successful note write answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Written {
    Note(Box<Note>),
    Deleted(Tombstone),
    Replayed(Replay),
}

/// Read a successful create, edit or delete. A replay (the [`REPLAYED`] header, or `replayed: true`) reads as
/// [`Written::Replayed`]. None when the answer is none of them.
pub fn read_written(answer: &Value, replayed_header: bool) -> Option<Written> {
    let replayed = replayed_header || answer.get("replayed").and_then(Value::as_bool) == Some(true);
    if replayed {
        return crate::lenient::object::<Replay>(answer)
            .filter(|replay| !replay.id.is_empty() && replay.revision > 0)
            .map(Written::Replayed);
    }
    if answer.get("body").is_some() {
        return Note::deserialize(answer).ok().map(|note| Written::Note(Box::new(note)));
    }
    Tombstone::deserialize(answer).ok().map(Written::Deleted)
}

/// `POST /v1/projects/{id}/memory/search`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    pub query: String,
    /// Provenance kinds of the last change.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    /// Every tag must match.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// A note in search results, without its body: read the body with [`note`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NoteSummary {
    pub id: String,
    pub revision: i64,
    pub title: String,
    pub tags: Vec<String>,
    pub updated_at: String,
    pub updated_by: Option<Provenance>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SearchResult {
    pub note: NoteSummary,
    pub score: f64,
    /// `exact` or `text`.
    #[serde(rename = "match")]
    pub matched: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct SearchAnswer {
    #[serde(default, deserialize_with = "objects")]
    pub results: Vec<SearchResult>,
}

/// `PUT /v1/projects/{id}/memory/grants/{botId}`. `write` implies `read`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SetGrantRequest {
    pub read: bool,
    pub write: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BotGrant {
    pub bot_id: String,
    pub project_id: String,
    pub read: bool,
    pub write: bool,
    pub granted_by: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct GrantList {
    #[serde(default, deserialize_with = "objects")]
    pub grants: Vec<BotGrant>,
}

/// Read `GET /v1/projects/{id}/memory/grants`. A grant without a bot is dropped.
pub fn read_grants(answer: &Value) -> Vec<BotGrant> {
    let mut grants = crate::lenient::read::<GrantList>(answer).grants;
    grants.retain(|grant| !grant.bot_id.is_empty());
    grants
}

/// Why Gateway asks for a fresh snapshot (410 `memory_reset_required`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetReason {
    /// The cursor is older than the 30 days Gateway keeps.
    Expired,
    /// The project's notes were purged: send no queued write, hold each for review.
    Purged,
    /// A snapshot page token expired.
    SnapshotExpired,
    Other,
}

/// What a refused memory call means for the client's cache and outbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The route is not served (memory or projects off, or an older Gateway): hide memory, keep cache and outbox.
    NotOn,
    /// The tables do not exist yet (503): try later, keep everything.
    Unavailable,
    /// The project is gone for the caller (404 `project_not_found`): purge the cache, hold the outbox.
    ProjectGone,
    /// The caller may not read (403 `memory_read_forbidden`, `memory_project_scope`): purge the cache, hold the
    /// outbox.
    ReadForbidden,
    /// The caller may read but not write (403 `memory_write_forbidden`, `bot_read_only`, `bots_policy_off`): keep the
    /// cache, keep the drafts for review.
    WriteForbidden,
    /// The project's memory switch is off (409 `project_memory_off`): pause, keep cache and outbox.
    MemoryOff,
    /// The project is archived (409 `project_archived`): it takes no note write.
    Archived,
    /// No live note has the ID (404 `note_not_found`). After a refused edit, this alone means the note is deleted.
    NoteNotFound,
    /// A create with a taken ID (409 `note_exists`): committed, and deleted since when `deleted`.
    NoteExists { revision: Option<i64>, deleted: bool },
    /// An edit or delete of a deleted note (409 `note_deleted`).
    NoteDeleted { revision: Option<i64> },
    /// A stale `If-Match` on a live note (412 `version_mismatch`).
    VersionMismatch { revision: Option<i64> },
    /// The write was made for an older generation (409 `memory_generation_changed`), or sent none after a purge (428
    /// `memory_generation_required`): void it, never resend it.
    GenerationChanged { generation: Option<i64> },
    /// The cursor or page token no longer works (410 `memory_reset_required`): read a fresh snapshot.
    ResetRequired(ResetReason),
    /// The same idempotency key with another request (422 `idempotency_key_reused`): a client defect.
    KeyReused,
    /// Anything else: a bad request, the sign-in, a server failure. The caller handles it as any call's.
    Other,
}

/// Classify a refused memory call by its status and Gateway's error body (`{"error": {"code", "details"}}`).
pub fn refusal(status: u16, answer: &Value) -> Refusal {
    let error = answer.get("error");
    let code = error.and_then(|error| error.get("code")).and_then(Value::as_str);
    let details = error.and_then(|error| error.get("details"));
    let number = |key: &str| details.and_then(|details| details.get(key)).and_then(Value::as_i64);
    if crate::error::not_offered(status, code) {
        return Refusal::NotOn;
    }
    match (status, code.unwrap_or("")) {
        (503, "project_memory_unavailable") => Refusal::Unavailable,
        (404, "project_not_found") => Refusal::ProjectGone,
        (403, "memory_read_forbidden" | "memory_project_scope") => Refusal::ReadForbidden,
        (403, "memory_write_forbidden" | "bot_read_only" | "bots_policy_off") => Refusal::WriteForbidden,
        (409, "project_memory_off") => Refusal::MemoryOff,
        (409, "project_archived") => Refusal::Archived,
        (404, "note_not_found") => Refusal::NoteNotFound,
        (409, "note_exists") => Refusal::NoteExists {
            revision: number("revision"),
            deleted: details
                .and_then(|details| details.get("deleted"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
        },
        (409, "note_deleted") => Refusal::NoteDeleted {
            revision: number("revision"),
        },
        (412, "version_mismatch") => Refusal::VersionMismatch {
            revision: number("revision"),
        },
        (409, "memory_generation_changed") | (428, "memory_generation_required") => Refusal::GenerationChanged {
            generation: number("generation"),
        },
        (410, "memory_reset_required") => Refusal::ResetRequired(
            match details
                .and_then(|details| details.get("reason"))
                .and_then(Value::as_str)
            {
                Some("expired") => ResetReason::Expired,
                Some("purged") => ResetReason::Purged,
                Some("snapshot_expired") => ResetReason::SnapshotExpired,
                _ => ResetReason::Other,
            },
        ),
        (422, "idempotency_key_reused") => Refusal::KeyReused,
        _ => Refusal::Other,
    }
}

#[cfg(test)]
#[path = "project_memory_tests.rs"]
mod tests;
