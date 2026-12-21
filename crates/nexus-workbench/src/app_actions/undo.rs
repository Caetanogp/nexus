//! Undo for the changes agents make through app actions. Each change that has an undo leaves its steps here under a
//! token: the agent gets the token in its answer, and the person gets an Undo notice that names the agent's session
//! ([`Notice`]). Either may undo it once. Kept in memory only, for [`KEEP`]: a restart forgets them.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Action, Owned, Runs, Step, action, args_object, run_store};
use crate::Workbench;
use crate::linked::{OrchCode, OrchError};

/// How long an undo stays: longer than the notice shows, so an agent can still undo after it.
pub const KEEP: Duration = Duration::from_secs(30 * 60);
/// The most undos kept: the oldest goes first.
pub(super) const MAX_KEPT: usize = 100;

/// What a window shows when an agent changed the app (`wb:app_action`): one line that names the session, and the
/// token its Undo sends back (`wb_app_action_undo`), when the change has one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    /// The session whose agent acted.
    pub thread_id: String,
    /// The action's id, such as `session.archive`.
    pub action: String,
    /// "“Clean up” archived 2 sessions."
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<String>,
}

struct Kept {
    caller: String,
    scope: String,
    steps: Vec<Step>,
    at: Instant,
}

/// The undos kept, by token.
#[derive(Default)]
pub(crate) struct Undos {
    kept: HashMap<String, Kept>,
}

impl Undos {
    fn keep(&mut self, token: String, kept: Kept) {
        let now = kept.at;
        self.kept.retain(|_, old| now.duration_since(old.at) < KEEP);
        while self.kept.len() >= MAX_KEPT {
            let Some(oldest) = self
                .kept
                .iter()
                .min_by_key(|(_, old)| old.at)
                .map(|(token, _)| token.clone())
            else {
                break;
            };
            self.kept.remove(&oldest);
        }
        self.kept.insert(token, kept);
    }
}

/// What an action did, as the person reads it after the session's name: "archived 2 sessions".
pub fn done_text(id: &str, result: &Value) -> String {
    let count = |key: &str| result[key].as_array().map_or(0, Vec::len);
    let some = |count: usize, what: &str| match count {
        1 => format!("1 {what}"),
        count => format!("{count} {what}s"),
    };
    let on = |key: &str| result[key].as_bool().unwrap_or(true);
    match id {
        "session.archive" => format!("archived {}", some(count("archived"), "session")),
        "session.restore" => format!("restored {}", some(count("restored"), "session")),
        "session.pin" if on("pinned") => format!("pinned {}", some(count("changed"), "session")),
        "session.pin" => format!("unpinned {}", some(count("changed"), "session")),
        "session.rename" => format!(
            "renamed a session to “{}”",
            result["title"].as_str().unwrap_or_default()
        ),
        "session.snooze" if result["until_ms"].as_i64().unwrap_or(0) == 0 => {
            format!("woke {}", some(count("changed"), "session"))
        }
        "session.snooze" => format!("snoozed {}", some(count("changed"), "session")),
        "project.pin" if on("pinned") => format!("pinned {}", some(count("changed"), "project")),
        "project.pin" => format!("unpinned {}", some(count("changed"), "project")),
        "project.archive" => format!("archived {}", some(count("archived"), "project")),
        "project.restore" => format!("restored {}", some(count("restored"), "project")),
        "project.fold" if on("folded") => format!("folded {}", some(count("changed"), "project")),
        "project.fold" => format!("unfolded {}", some(count("changed"), "project")),
        "project.create" => format!("created the project “{}”", result["name"].as_str().unwrap_or_default()),
        "project.link_folder" => "put a folder in a Gateway project".to_string(),
        "project.unlink_folder" => "took a folder out of its Gateway project".to_string(),
        "side_pane.toggle" if result["open"].as_bool().unwrap_or(false) => "showed the side pane".to_string(),
        "side_pane.toggle" => "hid the side pane".to_string(),
        "session.open" => "opened a session".to_string(),
        "settings.open" => "opened Settings".to_string(),
        "session.delete" => format!("deleted “{}”", result["title"].as_str().unwrap_or_default()),
        "setting.set" => {
            let value = match &result["value"] {
                Value::String(value) => value.clone(),
                value => value.to_string(),
            };
            format!("set {} to {value}", result["key"].as_str().unwrap_or("a setting"))
        }
        UNDO => "undid an earlier change".to_string(),
        id => format!("ran {id}"),
    }
}

/// The row an app action leaves in the transcript of the session that ran it: "App action session.archive: archived
/// 2 sessions (a, b)." The ids name what it touched, since titles change.
pub fn audit_text(id: &str, result: &Value) -> String {
    let touched: Vec<&str> = ["archived", "restored", "changed"]
        .iter()
        .filter_map(|key| result[*key].as_array())
        .flatten()
        .filter_map(Value::as_str)
        .chain(result["deleted"].as_str())
        .collect();
    let what = done_text(id, result);
    match touched.is_empty() {
        true => format!("App action {id}: {what}."),
        false => format!("App action {id}: {what} ({}).", touched.join(", ")),
    }
}

/// The undo action's id.
pub const UNDO: &str = "app.undo";

fn gone() -> OrchError {
    OrchError::new(
        OrchCode::BadInput,
        "That undo is gone: it was used, it expired, or Nexus restarted.",
    )
}

impl Workbench {
    fn app_undos(&self) -> std::sync::MutexGuard<'_, Undos> {
        self.inner.app_undos.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Shows the person what session `caller` (titled `title`) did with `action`, with Undo when `undo` is given, and
    /// records it in that session's transcript: the notice goes, the record stays.
    pub(crate) fn tell_app_action(
        &self,
        caller: &str,
        title: &str,
        action: &Action,
        result: &Value,
        undo: Option<String>,
    ) {
        let text = audit_text(action.id, result);
        if let Err(error) = self.append(caller, crate::event::WbEvent::notice(text)) {
            eprintln!("nexus-workbench: {caller}: {error}");
        }
        self.inner.host.emit(crate::Emit::AppAction(Notice {
            thread_id: caller.into(),
            action: action.id.into(),
            text: format!("“{title}” {}.", done_text(action.id, result)),
            undo,
        }));
    }

    /// Keeps `steps`, which undo a change session `caller` made, and answers their token.
    pub(crate) fn keep_app_undo(&self, caller: &str, steps: Vec<Step>) -> String {
        let token = format!("u_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        self.app_undos().keep(
            token.clone(),
            Kept {
                caller: caller.into(),
                scope: self.config().scope,
                steps,
                at: Instant::now(),
            },
        );
        token
    }

    /// Undoes the change `token` names, once: for the session that made it (`caller`), or for the person (None). Each
    /// step runs as an action of its own, so a session the person no longer owns is refused.
    pub fn undo_app_action(&self, token: &str, caller: Option<&str>) -> Result<Value, OrchError> {
        let kept = {
            let mut undos = self.app_undos();
            let usable = undos.kept.get(token).is_some_and(|kept| {
                kept.at.elapsed() < KEEP
                    && self.in_scope(&kept.scope)
                    && caller.is_none_or(|caller| caller == kept.caller)
            });
            if !usable {
                return Err(gone());
            }
            undos.kept.remove(token).ok_or_else(gone)?
        };
        let targets = Owned::new(self);
        let mut undone = Vec::with_capacity(kept.steps.len());
        for step in &kept.steps {
            let action = action(step.id).ok_or_else(gone)?;
            // A window step goes back to the window that shows the session that made the change.
            let outcome = match action.runs {
                Runs::Window(run) => {
                    super::window::run_window(self, &targets, &kept.caller, run, &args_object(&step.args)?)?
                }
                _ => run_store(self, &targets, action, &step.args)?,
            };
            undone.push(json!({"id": step.id, "result": outcome.result}));
        }
        Ok(json!({ "undone": undone }))
    }
}
