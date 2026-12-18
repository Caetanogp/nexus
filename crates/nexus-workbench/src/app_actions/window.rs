//! Window-backed actions: what an agent asks of a Nexus window, such as what it shows. The store's owner checks the
//! call and its targets here, then hands the window a typed [`WindowCommand`] through its host
//! ([`crate::Host::window`]): in the app, straight to the windows; in the background service, over the app's
//! connection (`nexus-host`'s `app_relay`, [`crate::app_socket::WINDOW_EVENT`]).
//!
//! The command goes to the window that shows the calling session, else to the window focused last. With no window
//! open, no window opens for it: the call is refused with `ui_unavailable`.
//!
//! Settings run here too ([`super::settings`]): the app's window process keeps them and their setters.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::store::{bad, flag, ids, ids_schema, text};
use super::{Outcome, Step, Targets};
use crate::Workbench;
use crate::linked::{OrchCode, OrchError};

/// How long a window has to answer. A window command changes what is on screen at once, so a longer wait means the
/// app is stuck or gone.
pub const WAIT: Duration = Duration::from_secs(10);

/// How long a window has to answer [`WindowCommand::CreateProject`]: the Gateway's calls, one per repository and
/// member, or, on this computer, cloning each repository.
pub const CREATE_WAIT: Duration = Duration::from_secs(180);

/// The longest a project's name may be, as the Gateway takes it.
const NAME_MAX: usize = 120;

/// What a window does for an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum WindowCommand {
    /// Answer what the window shows. Changes nothing.
    Read,
    /// Fold projects in the sidebar (`folded`), or unfold them, as a click on each project's head does. The window
    /// answers `{"changed": [ids], "folded"}`: the ids whose fold changed.
    FoldProjects { project_ids: Vec<String>, folded: bool },
    /// Open a session in the window, as its row does. Answers `{"view": …, "changed"}`.
    OpenSession { session_id: String },
    /// Open Settings at `section`: a page's slug, then `#` and a section or field anchor (`computer#servers`).
    /// Answers `{"view": …, "changed"}`; an unknown section is refused with `bad_input`.
    OpenSettings { section: String },
    /// Show (`Some(true)`) or hide the side pane, or toggle it (`None`). Answers `{"open", "changed"}`.
    SidePane { open: Option<bool> },
    /// Answer the settings `keys` ([`super::settings`]), each described with its value. Changes nothing.
    ReadSettings { keys: Vec<String> },
    /// Set setting `key` to `value`, already checked against the allowlist, with the setter its Settings control
    /// calls. Answers `{"key", "value", "was", "changed"}`; a value managed policy holds is refused with
    /// `policy_locked`.
    SetSetting { key: String, value: Value },
    /// Arrange the workspace as the worn theme says (`on`), or as Nexus's own. Answers `{"on", "changed"}`.
    ThemeLayout { on: bool },
    /// Make project `name` with `repos` (`owner/name`) as New project's Create does: the window fills its dialog and
    /// presses Create, so the person sees it made. `personal` makes it only the person's. Setup is optional: the
    /// project is ready once made. Answers `{"project_id", "name", "repos"}` for a Gateway project, or `{"folder",
    /// "name", "repos"}` for one on this computer (Local mode), once it is made.
    CreateProject {
        name: String,
        #[serde(default)]
        repos: Vec<String>,
        #[serde(default)]
        personal: bool,
    },
}

impl WindowCommand {
    /// How long the window has to answer this command.
    pub fn wait(&self) -> Duration {
        match self {
            WindowCommand::CreateProject { .. } => CREATE_WAIT,
            _ => WAIT,
        }
    }
}

/// A window command for session `caller`: the window that shows it takes the command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowCall {
    pub caller: String,
    #[serde(flatten)]
    pub command: WindowCommand,
}

/// A window-backed runner: checks the call's arguments and targets, and answers the command the window runs.
pub type WindowRun = fn(&dyn Targets, &Map<String, Value>) -> Result<WindowCommand, OrchError>;

/// The refusal when no window takes the command.
pub fn unavailable() -> OrchError {
    OrchError::new(
        OrchCode::UiUnavailable,
        "No Nexus window is open. Ask the person to open Nexus, or do it without the window.",
    )
}

/// The refusal on a server or a cloud machine when no Nexus app is connected to it: no window can take the command.
pub fn app_away() -> OrchError {
    OrchError::new(
        OrchCode::UiUnavailable,
        "The Nexus app is not connected to this machine. Ask the person to open Nexus on their computer, or do it \
         without the window.",
    )
}

/// A window's answer as it travels back over the app's connection: `{"ok": result}` or `{"error": {code, message}}`.
pub fn to_reply(answer: &Result<Value, OrchError>) -> Value {
    match answer {
        Ok(result) => json!({ "ok": result }),
        Err(error) => json!({ "error": error }),
    }
}

/// A window's answer from [`to_reply`]'s form. Anything else is a failure: the app answered something it should not.
pub fn from_reply(reply: Value) -> Result<Value, OrchError> {
    if let Some(error) = reply.get("error") {
        return Err(serde_json::from_value(error.clone()).unwrap_or_else(|_| {
            OrchError::from("The Nexus window answered an error it did not explain.".to_string())
        }));
    }
    match reply {
        Value::Object(mut reply) if reply.contains_key("ok") => Ok(reply.remove("ok").unwrap_or(Value::Null)),
        _ => Err(OrchError::from("The Nexus window gave no answer.".to_string())),
    }
}

pub(super) fn read_args() -> Value {
    json!({"type": "object", "properties": {}, "additionalProperties": false})
}

/// `window.read`: what the window shows.
pub(super) fn read(_: &dyn Targets, _: &Map<String, Value>) -> Result<WindowCommand, OrchError> {
    Ok(WindowCommand::Read)
}

pub(super) fn project_fold_args() -> Value {
    json!({"type": "object", "properties": {
        "project_ids": ids_schema("Project ids, from project.list."),
        "folded": {"type": "boolean", "description": "False unfolds. Default true."},
    }, "required": ["project_ids"], "additionalProperties": false})
}

/// `project.fold`: each project is one the caller may touch, found before the window changes.
pub(super) fn project_fold(targets: &dyn Targets, args: &Map<String, Value>) -> Result<WindowCommand, OrchError> {
    let folded = flag(args, "folded", true)?;
    let project_ids = ids(args, "project_ids")?
        .iter()
        .map(|id| targets.project(id).map(|project| project.id))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(WindowCommand::FoldProjects { project_ids, folded })
}

pub(super) fn session_open_args() -> Value {
    json!({"type": "object", "properties": {"session_id": {"type": "string"}}, "required": ["session_id"],
        "additionalProperties": false})
}

/// `session.open`: a session the caller may touch.
pub(super) fn session_open(targets: &dyn Targets, args: &Map<String, Value>) -> Result<WindowCommand, OrchError> {
    let id = text(args, "session_id")?.ok_or_else(|| bad("session_id is required."))?;
    let record = targets.session(id)?;
    Ok(WindowCommand::OpenSession {
        session_id: record.summary.id,
    })
}

pub(super) fn settings_open_args() -> Value {
    json!({"type": "object", "properties": {"section": {"type": "string",
        "description": "A Settings page's slug, optionally #section (computer, computer#servers, keyboard)."}},
        "required": ["section"], "additionalProperties": false})
}

/// `settings.open`: the window knows the pages, so it refuses an unknown one.
pub(super) fn settings_open(_: &dyn Targets, args: &Map<String, Value>) -> Result<WindowCommand, OrchError> {
    let section = text(args, "section")?
        .map(|section| section.trim().trim_start_matches("/settings").trim_matches('/'))
        .filter(|section| !section.is_empty())
        .ok_or_else(|| bad("section is a Settings page, such as computer or computer#servers."))?;
    Ok(WindowCommand::OpenSettings {
        section: section.to_string(),
    })
}

pub(super) fn side_pane_args() -> Value {
    json!({"type": "object", "properties": {"open": {"type": "boolean",
        "description": "True shows the side pane, false hides it. Omitted toggles it."}},
        "additionalProperties": false})
}

/// `side_pane.toggle`.
pub(super) fn side_pane(_: &dyn Targets, args: &Map<String, Value>) -> Result<WindowCommand, OrchError> {
    let open = match args.get("open") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(open)) => Some(*open),
        Some(_) => return Err(bad("open is true or false.")),
    };
    Ok(WindowCommand::SidePane { open })
}

pub(super) fn theme_layout_args() -> Value {
    json!({"type": "object", "properties": {"on": {"type": "boolean",
        "description": "True arranges the workspace as the theme says. Default false: Nexus's own layout."}},
        "additionalProperties": false})
}

/// `layout.theme`: with no arguments, the palette's Reset layout to default.
pub(super) fn theme_layout(_: &dyn Targets, args: &Map<String, Value>) -> Result<WindowCommand, OrchError> {
    Ok(WindowCommand::ThemeLayout {
        on: flag(args, "on", false)?,
    })
}

pub(super) fn project_create_args() -> Value {
    json!({"type": "object", "properties": {
        "name": {"type": "string", "description": "The project's name."},
        "repos": {"type": "array", "items": {"type": "string"}, "maxItems": super::MAX_ITEMS,
            "description": "Repositories as owner/name, from the organization's linked repositories. Optional."},
        "personal": {"type": "boolean",
            "description": "Only the person's project instead of the organization's. Default false."},
    }, "required": ["name"], "additionalProperties": false})
}

/// `project.create`: a name, and each repository as `owner/name`. The window checks the repositories against the
/// organization's linked ones.
pub(super) fn project_create(_: &dyn Targets, args: &Map<String, Value>) -> Result<WindowCommand, OrchError> {
    let name = text(args, "name")?
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| bad("name is the project's name."))?;
    if name.chars().count() > NAME_MAX {
        return Err(bad(format!("name is at most {NAME_MAX} characters.")));
    }
    let repos = match args.get("repos") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(values)) if values.is_empty() => Vec::new(),
        Some(_) => ids(args, "repos")?,
    };
    if let Some(odd) = repos.iter().find(|repo| !owner_name(repo)) {
        return Err(bad(format!("{odd} is not owner/name, such as acme/web.")));
    }
    Ok(WindowCommand::CreateProject {
        name: name.to_string(),
        repos,
        personal: flag(args, "personal", false)?,
    })
}

/// `owner/name`: two parts, neither empty.
fn owner_name(repo: &str) -> bool {
    matches!(repo.split_once('/'), Some((owner, name)) if !owner.is_empty() && !name.is_empty() && !name.contains('/'))
}

/// The lookups of a call that names no session or project: each is refused.
struct NoTargets;

impl Targets for NoTargets {
    fn session(&self, _: &str) -> Result<crate::store::ThreadRecord, OrchError> {
        Err(bad("Name no session here."))
    }
    fn sessions(&self) -> Result<Vec<crate::store::ThreadRecord>, OrchError> {
        Err(bad("Name no session here."))
    }
    fn project(&self, _: &str) -> Result<crate::event::Project, OrchError> {
        Err(bad("Name no project here."))
    }
    fn projects(&self) -> Result<Vec<crate::event::Project>, OrchError> {
        Err(bad("Name no project here."))
    }
}

/// The command a window runs for `action` with no arguments, as its own palette row asks it (`super::bare`): the
/// window is the person's, so no policy gate stands between. None: `action` is not a window action.
pub fn bare_command(action: &super::Action) -> Option<Result<WindowCommand, OrchError>> {
    match action.runs {
        super::Runs::Window(run) => Some(run(&NoTargets, &Map::new())),
        _ => None,
    }
}

/// The steps that undo what the window did for `command`, from its answer. A fold unfolds what it folded and a side
/// pane goes back as it was. Opening a session or Settings has none: the window's Back returns, and the agent
/// changed nothing of the person's.
fn undo_of(command: &WindowCommand, result: &Value) -> Vec<Step> {
    match command {
        WindowCommand::FoldProjects { folded, .. } => match result["changed"].as_array() {
            Some(changed) if !changed.is_empty() => vec![Step {
                id: "project.fold",
                args: json!({"project_ids": changed, "folded": !folded}),
            }],
            _ => Vec::new(),
        },
        WindowCommand::SidePane { .. } if result["changed"] == true => match result["open"].as_bool() {
            Some(open) => vec![Step {
                id: "side_pane.toggle",
                args: json!({ "open": !open }),
            }],
            None => Vec::new(),
        },
        WindowCommand::ThemeLayout { on } if result["changed"] == true => vec![Step {
            id: "layout.theme",
            args: json!({ "on": !on }),
        }],
        // A setting goes back to the value the window had before.
        WindowCommand::SetSetting { key, .. } if result["changed"] == true && !result["was"].is_null() => {
            vec![Step {
                id: "setting.set",
                args: json!({"key": key, "value": result["was"]}),
            }]
        }
        _ => Vec::new(),
    }
}

/// Runs window action `run` for session `caller` with `args`: the targets are checked here, then the window runs the
/// command. Blocking: the window may take up to [`WAIT`].
pub fn run_window(
    workbench: &Workbench,
    targets: &dyn Targets,
    caller: &str,
    run: WindowRun,
    args: &Map<String, Value>,
) -> Result<Outcome, OrchError> {
    let command = run(targets, args)?;
    let result = workbench.inner.host.window(WindowCall {
        caller: caller.to_string(),
        command: command.clone(),
    })?;
    let undo = undo_of(&command, &result);
    Ok(Outcome { result, undo })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_socket::WindowRelayed;

    #[test]
    fn an_answer_and_a_refusal_cross_the_apps_connection_unchanged() {
        let done = Ok(json!({"view": {"kind": "settings"}}));
        assert_eq!(from_reply(to_reply(&done)), done);
        let refused = Err(unavailable());
        assert_eq!(from_reply(to_reply(&refused)), refused);
        // Anything else is the app's failure, never a result.
        for odd in [json!(null), json!({"result": 1}), json!({"error": "text"})] {
            assert_eq!(from_reply(odd).map_err(|error| error.code), Err(OrchCode::Failed));
        }
    }

    fn create(args: Value) -> Result<WindowCommand, OrchError> {
        let Value::Object(args) = args else { unreachable!() };
        project_create(&NoTargets, &args)
    }

    #[test]
    fn project_create_takes_a_name_and_owner_name_repositories() {
        assert_eq!(
            create(json!({"name": "  Checkout ", "repos": ["acme/web", "acme/web", "acme/api"]})),
            Ok(WindowCommand::CreateProject {
                name: "Checkout".into(),
                repos: vec!["acme/web".into(), "acme/api".into()],
                personal: false,
            })
        );
        assert_eq!(
            create(json!({"name": "Mine", "repos": [], "personal": true})),
            Ok(WindowCommand::CreateProject {
                name: "Mine".into(),
                repos: Vec::new(),
                personal: true,
            })
        );
        for refused in [
            json!({}),
            json!({"name": "  "}),
            json!({"name": "x".repeat(NAME_MAX + 1)}),
            json!({"name": "A", "repos": ["web"]}),
            json!({"name": "A", "repos": ["acme/web/extra"]}),
            json!({"name": "A", "repos": "acme/web"}),
            json!({"name": "A", "personal": "yes"}),
        ] {
            assert_eq!(
                create(refused.clone()).map_err(|error| error.code),
                Err(OrchCode::BadInput),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_create_waits_longer_and_crosses_the_connection_unchanged() {
        let command = WindowCommand::CreateProject {
            name: "Checkout".into(),
            repos: vec!["acme/web".into()],
            personal: false,
        };
        let sent = serde_json::to_value(&command).expect("encodes");
        assert_eq!(sent["command"], "create_project");
        assert_eq!(serde_json::from_value::<WindowCommand>(sent).ok(), Some(command));
        // An older sender that leaves out the optional fields still reads.
        assert_eq!(
            serde_json::from_value::<WindowCommand>(json!({"command": "create_project", "name": "A"})).ok(),
            Some(WindowCommand::CreateProject {
                name: "A".into(),
                repos: Vec::new(),
                personal: false,
            })
        );
    }

    #[test]
    fn a_relayed_command_names_its_caller_and_organization() {
        let relayed = WindowRelayed {
            id: 7,
            scope: "gw|acme".into(),
            call: WindowCall {
                caller: "t1".into(),
                command: WindowCommand::Read,
            },
        };
        let payload = relayed.payload();
        assert_eq!(payload["call"], json!({"caller": "t1", "command": "read"}));
        assert_eq!(WindowRelayed::from_payload(&payload), Some(relayed.clone()));
        assert_eq!(WindowRelayed::from_payload(&json!({"id": 7, "scope": "gw|acme"})), None);
        let reply = relayed.reply(&Err(unavailable()));
        assert_eq!(reply["id"], 7);
        assert_eq!(reply["reply"]["error"]["code"], "ui_unavailable");
    }
}
