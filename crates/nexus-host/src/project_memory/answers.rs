//! What a cloud session's memory tools answer in a synced project: `recall` on the project's notes as the last pull
//! left them, and the words of each outcome. Every answer names the project's memory as the scope.

use nexus_client::mcp::tool_result;
use nexus_client::project_memory::Note;

use super::request::version;
use serde_json::{Value, json};

/// A query's full notes, and the summaries after them, as the local `recall` gives them.
const FULL: usize = 10;
const MORE: usize = 50;
const PREVIEW_CHARS: usize = 200;

/// A saved note's answer when this machine could not name its cache, so it gives no version to edit with.
pub(crate) const RECALL_FOR_VERSION: &str = "Recall the note for the version an edit needs.";
pub(crate) const SAVED: &str =
    "Saved to this project's memory in Nexus. Everyone with access to the project can read it.";
pub(crate) const UNREACHABLE: &str =
    "Could not reach Nexus to read or change this project's memory. Nothing was changed. Try again in a moment.";
pub(crate) const DENIED: &str =
    "This session can no longer read or change this project's memory in Nexus. Nothing was changed.";
pub(crate) const RESET: &str = "Not saved: this project's notes were reset in Nexus. Recall the notes, then make the change again without operationId.";
pub(crate) const VOID: &str = "Outcome unknown: this project's notes were reset in Nexus since this change was made, so it can't be tried again. Recall the notes, then make it again if it is still needed.";
pub(crate) const UNKNOWN_NOW: &str =
    "Outcome unknown: Nexus can't confirm this change now. Recall later to check before you try again.";
pub(crate) const GONE: &str =
    "Outcome unknown: the note this change named was deleted since. Recall the notes to see where things stand.";

pub(crate) const DELETED: &str = "Deleted from this project's memory in Nexus.";
pub(crate) const CHANGED: &str =
    "Not saved: the note changed since you read it. Recall it, then make the change again without operationId.";
/// A create whose note ID Gateway already holds: this change was not made.
pub(crate) const NOTE_EXISTS: &str = "A note with this change's id already exists, so this change was not saved. Recall to check it, then make the change again without operationId if needed.";
pub(crate) const NOTE_GONE: &str =
    "Not saved: that note is no longer in this project's memory. Recall the notes to see where things stand.";
pub(crate) const OFF: &str =
    "Not saved: this project's memory is off in Nexus now. Make the change again without operationId.";
pub(crate) const READ_ONLY: &str = "Not saved: this session may read this project's memory but not change it.";
pub(crate) const ARCHIVED: &str = "Not saved: this project is archived in Nexus.";
pub(crate) const REFUSED: &str =
    "Not saved: Nexus refused this change. Make it again without operationId if it is still needed.";
pub(crate) const NOT_THIS_SESSION: &str =
    "That operationId belongs to another session. Leave it out to make a new change.";
pub(crate) const DENIED_UNKNOWN: &str = "Outcome unknown: this session can no longer read or change this project's memory in Nexus, so it can't confirm this change.";
pub(crate) const NO_RECORD: &str = "This machine has no record of that operationId, so it can't tell whether that change was saved. Recall the notes, then make the change again without operationId if it is still needed.";
pub(crate) const OTHER_CHANGE: &str =
    "That operationId was used for another change. Leave it out to make a new change.";
pub(crate) const UNCHECKED: &str =
    "Could not reach Nexus to check this change's outcome. Try again in a moment with the same operationId.";
pub(crate) const NOT_RECORDED: &str = "This machine could not read or keep its record of changes to this project's memory. Nothing was sent. Try again in a moment.";

/// The scope every answer names.
pub(crate) fn scope(project: &str) -> Value {
    json!({ "scope": "project", "project": { "id": project } })
}

fn with_scope(mut value: Value, project: &str) -> Value {
    if let (Some(object), Value::Object(scope)) = (value.as_object_mut(), scope(project)) {
        object.extend(scope);
    }
    value
}

/// A successful tool result, with the scope.
pub(crate) fn done(value: Value, project: &str) -> Value {
    tool_result(&with_scope(value, project), false)
}

/// A failed tool result: `message`, with the scope and any `extra` fields (`retryable`, `operationId`, ...).
pub(crate) fn failed(message: &str, project: &str, extra: Value) -> Value {
    let mut value = with_scope(json!({ "message": message }), project);
    if let (Some(object), Value::Object(extra)) = (value.as_object_mut(), extra) {
        object.extend(extra);
    }
    tool_result(&value, true)
}

/// No answer settled a write: it may or may not be saved, and the same `operation` can be tried again safely.
pub(crate) fn unconfirmed(operation: &str, project: &str) -> Value {
    failed(
        &format!(
            "Nexus did not confirm this change, so it may or may not be saved. To try again safely, call the same tool with the same arguments and operationId {operation}."
        ),
        project,
        json!({ "retryable": true, "operationId": operation }),
    )
}

/// `recall` on `notes`: one note by `id`, the notes that match `query`, or all of them in brief.
/// `generation` is the memory generation the pull read: each note's `version` names it, and an edit passes it back.
pub(crate) fn recall(
    notes: &[Note],
    arguments: &Value,
    project: &str,
    generation: u64,
    binding: &str,
) -> Result<Value, String> {
    let id = arguments["id"].as_str();
    let query = arguments["query"].as_str();
    if id.is_some() && query.is_some() {
        return Err("Use either an ID or a text query for recall.".into());
    }
    let mut notes: Vec<&Note> = notes.iter().collect();
    // Newest first.
    notes.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    if let Some(id) = id {
        let note = notes
            .into_iter()
            .find(|note| note.id == id)
            .ok_or("That note is not in this project's memory. It may have been deleted.")?;
        return Ok(with_scope(full(note, generation, binding), project));
    }
    if let Some(query) = query {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Err("Enter text to search the project's memory.".into());
        }
        let found: Vec<&Note> = notes.into_iter().filter(|note| matches(note, &words)).collect();
        let total = found.len();
        let full_notes: Vec<Value> = found
            .iter()
            .take(FULL)
            .map(|note| full(note, generation, binding))
            .collect();
        let more: Vec<Value> = found
            .iter()
            .skip(FULL)
            .take(MORE)
            .map(|note| brief(note, generation, binding))
            .collect();
        return Ok(with_scope(
            json!({ "notes": full_notes, "more": more, "total": total }),
            project,
        ));
    }
    let all: Vec<Value> = notes.into_iter().map(|note| brief(note, generation, binding)).collect();
    Ok(with_scope(json!({ "notes": all }), project))
}

fn full(note: &Note, generation: u64, binding: &str) -> Value {
    json!({
        "id": note.id, "version": version(generation, note.revision, binding, &note.id), "revision": note.revision, "title": note.title, "text": note.body, "tags": note.tags,
        "updatedAt": note.updated_at, "updatedBy": note.updated_by.as_ref().map(|by| &by.kind),
    })
}

fn brief(note: &Note, generation: u64, binding: &str) -> Value {
    let preview: String = note.body.chars().take(PREVIEW_CHARS).collect();
    json!({ "id": note.id, "version": version(generation, note.revision, binding, &note.id), "revision": note.revision, "title": note.title, "preview": preview })
}

fn matches(note: &Note, words: &[String]) -> bool {
    let haystack = [&note.title, &note.body]
        .into_iter()
        .chain(&note.tags)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();
    words.iter().all(|word| haystack.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_memory::fakes::note;

    fn notes() -> Vec<Note> {
        let mut older = note("note_aaaa", 2, "Release", "Run the release on Fridays");
        older["updatedAt"] = "2026-12-01T00:00:00.000Z".into();
        let mut newer = note("note_bbbb", 1, "VPN", "Use the VPN for staging-42 work");
        newer["updatedAt"] = "2026-12-10T00:00:00.000Z".into();
        [older, newer]
            .into_iter()
            .map(|note| serde_json::from_value(note).expect("a note"))
            .collect()
    }

    #[test]
    fn recall_names_the_project_and_gives_the_version_to_edit_with() {
        let all = recall(&notes(), &json!({}), "prj_1", 3, "b").expect("a list");
        assert_eq!(all["scope"], "project");
        assert_eq!(all["project"]["id"], "prj_1");
        let ids: Vec<&str> = all["notes"]
            .as_array()
            .expect("notes")
            .iter()
            .filter_map(|n| n["id"].as_str())
            .collect();
        assert_eq!(ids, ["note_bbbb", "note_aaaa"], "newest first");
        assert_eq!(all["notes"][1]["version"], version(3, 2, "b", "note_aaaa"));

        let one = recall(&notes(), &json!({"id": "note_aaaa"}), "prj_1", 3, "b").expect("a note");
        assert_eq!(
            (one["text"].as_str(), one["version"].as_str()),
            (
                Some("Run the release on Fridays"),
                Some(version(3, 2, "b", "note_aaaa").as_str())
            )
        );
        assert!(recall(&notes(), &json!({"id": "note_gone"}), "prj_1", 3, "b").is_err());

        let found = recall(&notes(), &json!({"query": "STAGING-42 vpn"}), "prj_1", 3, "b").expect("found");
        assert_eq!(found["total"], 1);
        assert_eq!(found["notes"][0]["id"], "note_bbbb");
        assert!(recall(&notes(), &json!({"id": "x", "query": "y"}), "prj_1", 3, "b").is_err());
    }

    #[test]
    fn a_failure_names_the_project_and_how_to_try_again() {
        let answer = unconfirmed("op-1", "prj_1");
        assert_eq!(answer["isError"], true);
        let text: Value = serde_json::from_str(answer["content"][0]["text"].as_str().expect("text")).expect("json");
        assert_eq!(
            (text["operationId"].as_str(), text["retryable"].as_bool()),
            (Some("op-1"), Some(true))
        );
        assert_eq!(text["scope"], "project");
        assert!(!text["message"].as_str().expect("message").contains("not saved"));
    }
}
