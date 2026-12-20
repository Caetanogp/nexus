//! A cloud session's memory write as one Gateway request, derived from the tool's arguments alone, so a retry with the
//! same `operationId` sends the same request: the same `Idempotency-Key`, note ID, `If-Match`, memory generation and
//! body.

use nexus_client::project_memory as routes;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

/// Gateway keeps receipts 30 days. A retry older than this could find none, so the host refuses it.
pub(crate) const RETRY_DAYS: u64 = 29;
/// A note's title: at most this many characters (the contract's bound).
const TITLE_CHARS: usize = 200;
/// The namespace of the note IDs the host makes from operation IDs.
const NOTE_NAMESPACE: Uuid = Uuid::from_u128(0x6e78_6d65_6d6f_7279_9a1c_2b3d_4e5f_6071);

/// One write, as sent and as stored with its operation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WriteRequest {
    pub method: String,
    pub path: String,
    pub note: String,
    /// The revision the caller read (`If-Match`), for an edit or a delete.
    pub if_match: Option<u64>,
    pub key: String,
    pub generation: u64,
    pub body: Option<Value>,
}

/// What the session's pull holds of the note an edit changes: its title and tags, which the edit keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Seen {
    pub title: String,
    pub tags: Vec<String>,
}

/// What an edit or a delete without the version its recall gave is told.
pub(crate) const NO_VERSION: &str = "This note is in the project's shared memory. Recall it first and pass its version, so you don't overwrite a newer change.";
pub(crate) const OLD_VERSION: &str =
    "This project's memory was reset since that recall. Recall the note again and pass its new version.";

/// What an edit or a delete with a version recall did not give for that note is told.
pub(crate) const BAD_VERSION: &str = "That version is not one recall gave. Recall the note again.";

/// The version `recall` gives for note `note`: `generation.revision.tag.`, the token Desktop's tools give too. The tag
/// binds it to the note and to the store it was read from (`binding`, the host cache's instance), so a token for one
/// note never authorizes a change to another at the same revision. The last part names a draft queued on Desktop, and
/// is empty here.
pub(crate) fn version(generation: u64, revision: i64, binding: &str, note: &str) -> String {
    format!("{generation}.{revision}.{}.", tag(binding, note))
}

/// The first 16 hex characters of SHA-256 over `binding`, U+001F and the note's ID.
fn tag(binding: &str, note: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{binding}\u{1f}{note}").as_bytes());
    digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect()
}

/// A version's memory generation, revision and tag. None: not one recall gave. The host's versions name no queued draft,
/// so the last part is empty; the numbers are within the wire's signed range.
fn parse_version(version: &str) -> Option<(u64, u64, &str)> {
    let mut parts = version.splitn(4, '.');
    let number = |part: Option<&str>| {
        let part = part?;
        let value: u64 = part.parse().ok()?;
        (part.bytes().all(|b| b.is_ascii_digit()) && i64::try_from(value).is_ok()).then_some(value)
    };
    let generation = number(parts.next())?;
    let revision = number(parts.next())?;
    let tag = parts.next()?;
    let is_tag = tag.len() == 16 && tag.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    (is_tag && parts.next()?.is_empty()).then_some((generation, revision, tag))
}

/// The version an edit or a delete passed, checked against the note it names and this store before anything is read
/// or sent: its generation and revision. The generation is checked after the pull, which learns the current one.
pub(crate) fn checked_version(name: &str, arguments: &Value, binding: &str) -> Result<Option<(u64, u64)>, String> {
    if !matches!(name, "edit" | "forget") {
        return Ok(None);
    }
    let note = arguments["id"]
        .as_str()
        .filter(|id| valid_note_id(id))
        .ok_or("Enter the note's ID, as recall gave it.")?;
    let version = arguments["version"].as_str().ok_or(NO_VERSION)?;
    let (generation, revision, given) = parse_version(version).ok_or(BAD_VERSION)?;
    if given != tag(binding, note) {
        return Err(BAD_VERSION.into());
    }
    Ok(Some((generation, revision)))
}

/// The method tool `tool`'s writes use.
pub(crate) fn method_of(tool: &str) -> Option<&'static str> {
    match tool {
        "remember" => Some("POST"),
        "edit" => Some("PUT"),
        "forget" => Some("DELETE"),
        _ => None,
    }
}

/// The request for tool `name` with `arguments`, on `project` at memory `generation`. `seen` is the cached note an
/// edit names, as the pull before it left it. `binding` is the cache's instance, which the version's tag names. `If-Match` is always the revision of the version the agent passed, never
/// the cache's: a newer change is refused by Gateway (412), not overwritten. `Err`: what the agent is told.
pub(crate) fn derive(
    name: &str,
    arguments: &Value,
    project: &str,
    generation: u64,
    seen: Option<&Seen>,
    binding: &str,
) -> Result<WriteRequest, String> {
    let key = arguments["operationId"]
        .as_str()
        .ok_or("This change has no operation id.")?;
    let text = || {
        arguments["text"]
            .as_str()
            .filter(|text| !text.trim().is_empty())
            .ok_or("Enter text for the note.")
    };
    let note_id = || {
        arguments["id"]
            .as_str()
            .filter(|id| valid_note_id(id))
            .ok_or("Enter the note's ID, as recall gave it.")
    };
    // The revision of the version the agent passed for `note`, checked before anything is read or sent.
    let revision = |_note: &str| -> Result<u64, String> {
        let (read_at, revision) = checked_version(name, arguments, binding)?.ok_or(BAD_VERSION)?;
        if read_at != generation {
            return Err(OLD_VERSION.into());
        }
        Ok(revision)
    };
    let request = |method: &str, note: &str, if_match, body| WriteRequest {
        method: method.into(),
        path: if method == "POST" {
            routes::notes(project)
        } else {
            routes::note(project, note)
        },
        note: note.into(),
        if_match,
        key: key.into(),
        generation,
        body,
    };
    match name {
        "remember" => {
            match arguments["scope"].as_str() {
                None | Some("project") => {}
                Some(_) => {
                    return Err("This project keeps its notes in its Nexus project memory. Leave scope out.".into());
                }
            }
            let note = Uuid::new_v5(&NOTE_NAMESPACE, format!("{project}/{key}").as_bytes()).to_string();
            let body = routes::CreateNoteRequest {
                id: note.clone(),
                title: title(arguments)?,
                body: text()?.into(),
                ..Default::default()
            };
            Ok(request("POST", &note, None, Some(json!(body))))
        }
        "edit" => {
            let note = note_id()?;
            let revision = revision(note)?;
            // The title and tags the edit keeps. A newer revision than the agent's is sent anyway: Gateway refuses it.
            let seen = seen.ok_or("That note is not in this project's memory. It may have been deleted.")?;
            let name = arguments["name"]
                .as_str()
                .map(str::trim)
                .filter(|name| !name.is_empty());
            let title = match name {
                Some(name) => cut(name),
                None => seen.title.clone(),
            };
            let body = routes::EditNoteRequest {
                title,
                body: text()?.into(),
                tags: seen.tags.clone(),
            };
            Ok(request("PUT", note, Some(revision), Some(json!(body))))
        }
        "forget" => {
            let note = note_id()?;
            Ok(request("DELETE", note, Some(revision(note)?), None))
        }
        _ => Err("Not a change to the project's notes.".into()),
    }
}

/// A note's title: its name, else its description, else the first line of its text that is not blank, cut to 200
/// characters.
pub(crate) fn title(arguments: &Value) -> Result<String, String> {
    let given = |key: &str| arguments[key].as_str().map(str::trim).filter(|value| !value.is_empty());
    let line = || {
        arguments["text"]
            .as_str()?
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
    };
    given("name")
        .or_else(|| given("description"))
        .or_else(line)
        .map(cut)
        .ok_or_else(|| "Enter text for the note.".into())
}

fn cut(text: &str) -> String {
    text.chars().take(TITLE_CHARS).collect()
}

/// Gateway's note IDs: 8 to 128 of `[A-Za-z0-9_-]`.
pub(crate) fn valid_note_id(id: &str) -> bool {
    (8..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Whether `operation` is one a session made (a UUIDv7) no more than [`RETRY_DAYS`] before `now_secs`.
pub(crate) fn fresh(operation: &str, now_secs: u64) -> Result<(), String> {
    let made = Uuid::parse_str(operation)
        .ok()
        .filter(|id| id.get_version_num() == 7)
        .and_then(|id| id.get_timestamp())
        .map(|stamp| stamp.to_unix().0)
        .ok_or("That operationId is not one this session made. Leave it out to make a new change.")?;
    if now_secs.saturating_sub(made) > RETRY_DAYS * 24 * 60 * 60 {
        return Err(
            "This change is too old to try again safely. Recall the notes, then make it again if it is still needed."
                .into(),
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "request_tests.rs"]
mod tests;
