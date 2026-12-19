//! The store-backed actions. Each calls the [`Workbench`] function the app's own `wb_*` command calls, so the app
//! sees the change through its usual event, and each change returns the steps that undo it.

use serde_json::{Map, Value, json};

use super::{MAX_ITEMS, Outcome, Step, Targets};
use crate::linked::{OrchCode, OrchError};
use crate::store::ThreadRecord;
use crate::{ThreadPatch, Workbench};

/// The most sessions `session.list` returns.
const MAX_LISTED: usize = 200;
/// The longest snooze, in minutes: 30 days.
const MAX_SNOOZE_MINUTES: i64 = 30 * 24 * 60;

pub(super) fn bad(message: impl Into<String>) -> OrchError {
    OrchError::new(OrchCode::BadInput, message)
}

pub(super) fn ids_schema(what: &str) -> Value {
    json!({"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": MAX_ITEMS, "description": what})
}

pub(super) fn no_args() -> Value {
    json!({"type": "object", "properties": {}, "additionalProperties": false})
}

pub(super) fn session_list_args() -> Value {
    json!({"type": "object", "properties": {
        "project_id": {"type": "string"},
        "query": {"type": "string", "description": "Words in the title."},
        "archived": {"type": "boolean", "description": "List archived sessions instead. Default false."},
    }, "additionalProperties": false})
}

pub(super) fn session_ids_args() -> Value {
    json!({"type": "object", "properties": {"session_ids": ids_schema("Session ids, from session.list.")},
        "required": ["session_ids"], "additionalProperties": false})
}

pub(super) fn session_pin_args() -> Value {
    json!({"type": "object", "properties": {
        "session_ids": ids_schema("Session ids, from session.list."),
        "pinned": {"type": "boolean", "description": "False unpins. Default true."},
    }, "required": ["session_ids"], "additionalProperties": false})
}

pub(super) fn session_rename_args() -> Value {
    json!({"type": "object", "properties": {"session_id": {"type": "string"}, "title": {"type": "string"}},
        "required": ["session_id", "title"], "additionalProperties": false})
}

pub(super) fn session_snooze_args() -> Value {
    json!({"type": "object", "properties": {
        "session_ids": ids_schema("Session ids, from session.list."),
        "minutes": {"type": "integer", "minimum": 0, "maximum": MAX_SNOOZE_MINUTES, "description": "0 wakes them."},
        "until_ms": {"type": "integer", "minimum": 0, "description": "Or an end time, ms since the epoch. 0 wakes them."},
    }, "required": ["session_ids"], "additionalProperties": false})
}

pub(super) fn project_ids_args() -> Value {
    json!({"type": "object", "properties": {"project_ids": ids_schema("Project ids, from project.list.")},
        "required": ["project_ids"], "additionalProperties": false})
}

pub(super) fn project_pin_args() -> Value {
    json!({"type": "object", "properties": {
        "project_ids": ids_schema("Project ids, from project.list."),
        "pinned": {"type": "boolean", "description": "False unpins. Default true."},
    }, "required": ["project_ids"], "additionalProperties": false})
}

/// The ids under `key`: one to [`MAX_ITEMS`] strings, each once, in their order.
pub(super) fn ids(args: &Map<String, Value>, key: &str) -> Result<Vec<String>, OrchError> {
    let Some(Value::Array(values)) = args.get(key) else {
        return Err(bad(format!("{key} is a list of ids.")));
    };
    if values.is_empty() || values.len() > MAX_ITEMS {
        return Err(bad(format!("{key} holds 1 to {MAX_ITEMS} ids.")));
    }
    let mut ids: Vec<String> = Vec::with_capacity(values.len());
    for value in values {
        let Some(id) = value.as_str().map(str::trim).filter(|id| !id.is_empty()) else {
            return Err(bad(format!("Each of {key} is an id.")));
        };
        if !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_string());
        }
    }
    Ok(ids)
}

pub(super) fn flag(args: &Map<String, Value>, key: &str, default: bool) -> Result<bool, OrchError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(bad(format!("{key} is true or false."))),
    }
}

pub(super) fn text<'a>(args: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, OrchError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => Err(bad(format!("{key} is text."))),
    }
}

/// Every session named under `session_ids`, found before any changes: one the caller may not touch refuses the call.
fn sessions(targets: &dyn Targets, args: &Map<String, Value>) -> Result<Vec<ThreadRecord>, OrchError> {
    ids(args, "session_ids")?.iter().map(|id| targets.session(id)).collect()
}

fn session_row(record: &ThreadRecord) -> Value {
    let summary = &record.summary;
    let mut row = json!({
        "id": summary.id,
        "title": summary.title,
        "project_id": summary.project_id,
        "status": summary.status,
        "agent": summary.agent,
    });
    let settled = summary.aside.settled_at.is_some();
    for (key, on) in [
        ("pinned", summary.pinned),
        ("archived", summary.archived),
        ("settled", settled),
    ] {
        if on {
            row[key] = Value::Bool(true);
        }
    }
    if let Some(until) = summary.aside.snoozed_until.filter(|until| *until > now_ms()) {
        row["snoozed_until"] = until.into();
    }
    if let Some(parent) = &summary.parent_thread_id {
        row["parent_id"] = parent.as_str().into();
    }
    row
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(super) fn session_list(
    _: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
) -> Result<Outcome, OrchError> {
    let project = text(args, "project_id")?;
    let archived = flag(args, "archived", false)?;
    let words: Vec<String> = text(args, "query")?
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let matching: Vec<Value> = targets
        .sessions()?
        .iter()
        .filter(|record| record.summary.archived == archived && !record.summary.side_chat)
        .filter(|record| project.is_none_or(|project| record.summary.project_id == project))
        .filter(|record| {
            let title = record.summary.title.to_lowercase();
            words.iter().all(|word| title.contains(word.as_str()))
        })
        .map(session_row)
        .collect();
    let more = matching.len().saturating_sub(MAX_LISTED);
    let mut result = json!({"sessions": matching.into_iter().take(MAX_LISTED).collect::<Vec<_>>()});
    if more > 0 {
        result["more"] = more.into();
    }
    Ok(Outcome {
        result,
        undo: Vec::new(),
    })
}

pub(super) fn project_list(_: &Workbench, targets: &dyn Targets, _: &Map<String, Value>) -> Result<Outcome, OrchError> {
    let projects: Vec<Value> = targets
        .projects()?
        .iter()
        .map(|project| {
            json!({"id": project.id, "name": project.name, "path": project.path,
                "pinned": project.pinned, "archived": project.archived})
        })
        .collect();
    Ok(Outcome {
        result: json!({ "projects": projects }),
        undo: Vec::new(),
    })
}

/// Applies `patch` to each of `records` that `wanted` keeps, in order. The ids it changed go back with the result; a
/// failure says how many changed before it.
fn patch_each(
    workbench: &Workbench,
    records: &[ThreadRecord],
    wanted: impl Fn(&ThreadRecord) -> bool,
    patch: impl Fn(&ThreadRecord) -> ThreadPatch,
) -> Result<Vec<String>, OrchError> {
    let mut changed = Vec::new();
    for record in records.iter().filter(|record| wanted(record)) {
        if let Err(error) = workbench.update(&record.summary.id, patch(record)) {
            return Err(OrchError::new(
                OrchCode::Failed,
                format!("{} of the sessions changed, then: {error}", changed.len()),
            ));
        }
        changed.push(record.summary.id.clone());
    }
    Ok(changed)
}

fn archive_sessions(
    workbench: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
    archived: bool,
) -> Result<Outcome, OrchError> {
    let records = sessions(targets, args)?;
    let changed = patch_each(
        workbench,
        &records,
        |record| record.summary.archived != archived,
        |_| ThreadPatch {
            archived: Some(archived),
            ..ThreadPatch::default()
        },
    )?;
    let undo = if changed.is_empty() {
        Vec::new()
    } else {
        let id = if archived { "session.restore" } else { "session.archive" };
        vec![Step {
            id,
            args: json!({ "session_ids": changed }),
        }]
    };
    let key = if archived { "archived" } else { "restored" };
    Ok(Outcome {
        result: json!({ key: changed }),
        undo,
    })
}

pub(super) fn session_archive(
    workbench: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
) -> Result<Outcome, OrchError> {
    archive_sessions(workbench, targets, args, true)
}

/// Brings archived or settled sessions back to the active list: the way an agent reaches a dormant session
/// (`snooze.rs`), which takes no message until then. It starts nothing; the next message does. Undo archives again the
/// ones that were archived; a settled one has no settle action to go back with.
pub(super) fn session_restore(
    workbench: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
) -> Result<Outcome, OrchError> {
    let records = sessions(targets, args)?;
    let was_archived: Vec<&str> = records
        .iter()
        .filter(|record| record.summary.archived)
        .map(|record| record.summary.id.as_str())
        .collect();
    let changed = patch_each(
        workbench,
        &records,
        |record| record.summary.dormant(),
        |record| ThreadPatch {
            archived: record.summary.archived.then_some(false),
            settled: record.summary.aside.settled_at.is_some().then_some(false),
            ..ThreadPatch::default()
        },
    )?;
    let archived_again: Vec<&String> = changed
        .iter()
        .filter(|id| was_archived.contains(&id.as_str()))
        .collect();
    let undo = if archived_again.is_empty() {
        Vec::new()
    } else {
        vec![Step {
            id: "session.archive",
            args: json!({ "session_ids": archived_again }),
        }]
    };
    Ok(Outcome {
        result: json!({ "restored": changed }),
        undo,
    })
}

pub(super) fn session_pin(
    workbench: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
) -> Result<Outcome, OrchError> {
    let pinned = flag(args, "pinned", true)?;
    let records = sessions(targets, args)?;
    let changed = patch_each(
        workbench,
        &records,
        |record| record.summary.pinned != pinned,
        |_| ThreadPatch {
            pinned: Some(pinned),
            ..ThreadPatch::default()
        },
    )?;
    let undo = if changed.is_empty() {
        Vec::new()
    } else {
        vec![Step {
            id: "session.pin",
            args: json!({"session_ids": changed, "pinned": !pinned}),
        }]
    };
    Ok(Outcome {
        result: json!({"changed": changed, "pinned": pinned}),
        undo,
    })
}

pub(super) fn session_rename(
    workbench: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
) -> Result<Outcome, OrchError> {
    let id = text(args, "session_id")?.ok_or_else(|| bad("session_id is required."))?;
    let title = text(args, "title")?
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .ok_or_else(|| bad("A session needs a title."))?;
    let record = targets.session(id)?;
    let before = record.summary.title.clone();
    if before == title {
        return Ok(Outcome {
            result: json!({ "title": title }),
            undo: Vec::new(),
        });
    }
    let summary = workbench.update(
        &record.summary.id,
        ThreadPatch {
            title: Some(title.to_string()),
            ..ThreadPatch::default()
        },
    )?;
    Ok(Outcome {
        result: json!({ "title": summary.title }),
        undo: vec![Step {
            id: "session.rename",
            args: json!({"session_id": record.summary.id, "title": before}),
        }],
    })
}

/// When the snooze ends, in ms since the epoch: None wakes the sessions.
fn snooze_until(args: &Map<String, Value>, now: i64) -> Result<Option<i64>, OrchError> {
    let number = |key: &str| match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_i64()
            .filter(|value| *value >= 0)
            .map(Some)
            .ok_or_else(|| bad(format!("{key} is a whole number, 0 or more."))),
    };
    match (number("minutes")?, number("until_ms")?) {
        (Some(_), Some(_)) => Err(bad("Give minutes or until_ms, not both.")),
        (None, None) => Err(bad("Give minutes, or until_ms.")),
        (Some(0), None) | (None, Some(0)) => Ok(None),
        (Some(minutes), None) if minutes > MAX_SNOOZE_MINUTES => {
            Err(bad(format!("Snooze for at most {MAX_SNOOZE_MINUTES} minutes.")))
        }
        (Some(minutes), None) => Ok(Some(now + minutes * 60_000)),
        (None, Some(until)) if until <= now => Ok(None),
        (None, Some(until)) if until > now + MAX_SNOOZE_MINUTES * 60_000 => {
            Err(bad(format!("Snooze for at most {MAX_SNOOZE_MINUTES} minutes.")))
        }
        (None, Some(until)) => Ok(Some(until)),
    }
}

pub(super) fn session_snooze(
    workbench: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
) -> Result<Outcome, OrchError> {
    let now = now_ms();
    let until = snooze_until(args, now)?;
    let records = sessions(targets, args)?;
    // Before the change: each session's own end, or 0 for one awake. The undo puts each back.
    let before = |record: &ThreadRecord| record.summary.aside.snoozed_until.filter(|at| *at > now).unwrap_or(0);
    let changed = patch_each(
        workbench,
        &records,
        |record| before(record) != until.unwrap_or(0),
        |_| ThreadPatch {
            snoozed_until: Some(until),
            ..ThreadPatch::default()
        },
    )?;
    let undo = records
        .iter()
        .filter(|record| changed.contains(&record.summary.id))
        .map(|record| Step {
            id: "session.snooze",
            args: json!({"session_ids": [record.summary.id], "until_ms": before(record)}),
        })
        .collect();
    Ok(Outcome {
        result: json!({"changed": changed, "until_ms": until.unwrap_or(0)}),
        undo,
    })
}

/// Sets each project's pin or archive, the way `wb_project_update` does. The ids it changed go back.
fn update_projects(
    workbench: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
    pinned: Option<bool>,
    archived: Option<bool>,
) -> Result<Vec<String>, OrchError> {
    let projects = ids(args, "project_ids")?
        .iter()
        .map(|id| targets.project(id))
        .collect::<Result<Vec<_>, _>>()?;
    let mut changed = Vec::new();
    for project in projects {
        let differs = pinned.is_some_and(|pinned| pinned != project.pinned)
            || archived.is_some_and(|archived| archived != project.archived);
        if !differs {
            continue;
        }
        if let Err(error) = workbench.update_project(&project.id, pinned, archived) {
            return Err(OrchError::new(
                OrchCode::Failed,
                format!("{} of the projects changed, then: {error}", changed.len()),
            ));
        }
        changed.push(project.id);
    }
    Ok(changed)
}

pub(super) fn project_pin(
    workbench: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
) -> Result<Outcome, OrchError> {
    let pinned = flag(args, "pinned", true)?;
    let changed = update_projects(workbench, targets, args, Some(pinned), None)?;
    let undo = if changed.is_empty() {
        Vec::new()
    } else {
        vec![Step {
            id: "project.pin",
            args: json!({"project_ids": changed, "pinned": !pinned}),
        }]
    };
    Ok(Outcome {
        result: json!({"changed": changed, "pinned": pinned}),
        undo,
    })
}

fn archive_projects(
    workbench: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
    archived: bool,
) -> Result<Outcome, OrchError> {
    let changed = update_projects(workbench, targets, args, None, Some(archived))?;
    let undo = if changed.is_empty() {
        Vec::new()
    } else {
        let id = if archived { "project.restore" } else { "project.archive" };
        vec![Step {
            id,
            args: json!({ "project_ids": changed }),
        }]
    };
    let key = if archived { "archived" } else { "restored" };
    Ok(Outcome {
        result: json!({ key: changed }),
        undo,
    })
}

pub(super) fn project_archive(
    workbench: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
) -> Result<Outcome, OrchError> {
    archive_projects(workbench, targets, args, true)
}

pub(super) fn project_restore(
    workbench: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
) -> Result<Outcome, OrchError> {
    archive_projects(workbench, targets, args, false)
}

pub(super) fn session_id_args() -> Value {
    json!({"type": "object", "properties": {"session_id": {"type": "string"}}, "required": ["session_id"],
        "additionalProperties": false})
}

/// What the person's card asks before `session.delete`, found before anything waits. A session never asks to delete
/// itself: its agent would end mid-call.
pub(super) fn session_delete_card(
    targets: &dyn Targets,
    caller: &str,
    args: &Map<String, Value>,
) -> Result<(String, String), OrchError> {
    let id = text(args, "session_id")?.ok_or_else(|| bad("session_id is required."))?;
    let record = targets.session(id)?;
    if record.summary.id == caller {
        return Err(bad("A session can't delete itself."));
    }
    Ok((
        format!("Delete “{}”?", record.summary.title),
        "Its transcript and the worktree Nexus made for it go for good. Uncommitted or unpushed work in that \
         worktree stops the delete."
            .to_string(),
    ))
}

/// Deletes a session as the app's Delete does (`wb_thread_delete`, [`Workbench::delete_thread_and_attachments`]),
/// never discarding uncommitted or unpushed work. Runs on a blocking thread of the app's runtime: the delete stops the
/// session's agent and waits for it. No undo.
pub(super) fn session_delete(
    workbench: &Workbench,
    targets: &dyn Targets,
    args: &Map<String, Value>,
) -> Result<Outcome, OrchError> {
    let id = text(args, "session_id")?.ok_or_else(|| bad("session_id is required."))?;
    let record = targets.session(id)?;
    let runtime = tokio::runtime::Handle::try_current()
        .map_err(|_| OrchError::new(OrchCode::Failed, "Nexus can't delete a session from here."))?;
    let attachments = workbench
        .attachments_root()
        .ok_or_else(|| "this app names no folder for them".to_string());
    let left = runtime
        .block_on(workbench.delete_thread_and_attachments(&record.summary.id, false, attachments))
        .map_err(|error| OrchError::new(OrchCode::Failed, error))?;
    let mut result = json!({"deleted": record.summary.id, "title": record.summary.title});
    if let Some(left) = left {
        result["left"] = left.into();
    }
    Ok(Outcome {
        result,
        undo: Vec::new(),
    })
}

#[cfg(test)]
pub(super) fn snooze_until_for_tests(args: &Map<String, Value>, now: i64) -> Result<Option<i64>, OrchError> {
    snooze_until(args, now)
}
