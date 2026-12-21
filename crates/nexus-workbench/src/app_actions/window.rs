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

/// The key of [`WindowCommand::Read`]'s answer that lists the person's servers. A machine's agent does not get it.
pub const READ_SERVERS: &str = "servers";

/// What a window does for an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum WindowCommand {
    /// Answer what the window shows, and each of the person's servers as `{"id", "state", "retryInSecs", "busy"}`:
    /// no name, error or host, which can name the host. A machine's agent does not get the servers. Changes nothing.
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
    /// Put local project `project_id`, a folder on this computer, in Gateway project `gateway_project_id`, as Import's
    /// Link does: the sidebar shows it in that project's group, and it becomes that project's copy here. Answers
    /// `{"project_id", "gateway_project_id", "was", "changed", "scope", "repo_key"}`: `was` is the project it was in
    /// before, and `repo_key` the repository of the link the window sends the store, when it lists the project.
    /// `restore` is an undo's: it puts back a pick whose project the window no longer lists.
    /// `if_rev` is an undo's too: the window refuses unless the folder's pick or drop is still at that revision, so an
    /// undo never puts back an old pick over a newer change. None: no check, as before.
    LinkFolder {
        project_id: String,
        gateway_project_id: String,
        #[serde(default)]
        restore: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        if_rev: Option<u64>,
    },
    /// Take local project `project_id` out of the Gateway project it is in. Answers `{"project_id", "was", "changed",
    /// "scope"}`. `if_rev` as for [`WindowCommand::LinkFolder`].
    UnlinkFolder {
        project_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        if_rev: Option<u64>,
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

pub(super) fn project_link_folder_args() -> Value {
    json!({"type": "object", "properties": {
        "project": {"type": "string", "description": "A project on this computer: its id from project.list, or its folder."},
        "gateway_project": {"type": "string", "description": "The Gateway project's id (prj_…)."},
        "undo_token": {"type": "string", "description": "Undo only: the token an earlier link's undo step carries. It puts back a pick whose Gateway project is no longer listed, unless the folder changed since."},
    }, "required": ["project", "gateway_project"], "additionalProperties": false})
}

/// An undo token a link or unlink gave: for one folder, the project it goes back to (None: out of every project), and
/// the revision the action left the folder at. A token works once, and only while the folder is still at that
/// revision. Tokens last as long as the undo steps that carry them ([`super::undo::KEEP`], [`super::undo::MAX_KEPT`]).
struct UndoToken {
    token: String,
    local: String,
    gateway: Option<String>,
    rev: Option<u64>,
    at: std::time::Instant,
}

/// Kept in memory: an undo after the app restarts checks the list as any link does.
static UNDO_TOKENS: std::sync::Mutex<Vec<UndoToken>> = std::sync::Mutex::new(Vec::new());

/// A token for the undo that puts `local` back in `gateway`, or out of every project, while it is at `rev`.
fn issue_undo(local: &str, gateway: Option<&str>, rev: Option<u64>) -> String {
    let token = uuid::Uuid::new_v4().to_string();
    if let Ok(mut tokens) = UNDO_TOKENS.lock() {
        keep_token(
            &mut tokens,
            UndoToken {
                token: token.clone(),
                local: local.to_string(),
                gateway: gateway.map(str::to_string),
                rev,
                at: std::time::Instant::now(),
            },
        );
    }
    token
}

/// Keeps `token` last, oldest first: past [`super::undo::MAX_KEPT`] the oldest goes, as the undo step that carries it
/// does.
fn keep_token(tokens: &mut Vec<UndoToken>, token: UndoToken) {
    tokens.retain(|old| old.at.elapsed() < super::undo::KEEP);
    while tokens.len() >= super::undo::MAX_KEPT {
        tokens.remove(0);
    }
    tokens.push(token);
}

/// The revision `token` was given at, when it was given for putting `local` back in `gateway` and is still kept. It
/// is used up.
fn redeem_undo(token: &str, local: &str, gateway: Option<&str>) -> Option<Option<u64>> {
    let mut tokens = UNDO_TOKENS.lock().ok()?;
    take_token(&mut tokens, token, local, gateway)
}

/// Takes `token` out of `tokens`, keeping the others in the order they were given, so the cap still drops the oldest.
fn take_token(tokens: &mut Vec<UndoToken>, token: &str, local: &str, gateway: Option<&str>) -> Option<Option<u64>> {
    let at = tokens.iter().position(|kept| {
        kept.token == token
            && kept.local == local
            && kept.gateway.as_deref() == gateway
            && kept.at.elapsed() < super::undo::KEEP
    })?;
    Some(tokens.remove(at).rev)
}

const UNKNOWN_TOKEN: &str = "That undo_token is not one an earlier step gave for this folder, or was used or expired.";

/// `project.link_folder`: a local project the caller may touch, and a Gateway project the window checks it lists.
pub(super) fn project_link_folder(
    targets: &dyn Targets,
    args: &Map<String, Value>,
) -> Result<WindowCommand, OrchError> {
    let project_id = local_project(targets, args)?;
    let gateway_project_id = text(args, "gateway_project")?
        .map(str::trim)
        .filter(|id| !id.is_empty() && !id.contains(char::is_whitespace))
        .ok_or_else(|| bad("gateway_project is the Gateway project's id, such as prj_…."))?;
    // Only an undo this action gave may skip the window's list check, and only while the folder is as it left it.
    let (restore, if_rev) = match text(args, "undo_token")? {
        None => (false, None),
        Some(token) => match redeem_undo(token, &project_id, Some(gateway_project_id)) {
            Some(rev) => (true, rev),
            None => return Err(bad(UNKNOWN_TOKEN)),
        },
    };
    Ok(WindowCommand::LinkFolder {
        project_id,
        gateway_project_id: gateway_project_id.to_string(),
        restore,
        if_rev,
    })
}

pub(super) fn project_unlink_folder_args() -> Value {
    json!({"type": "object", "properties": {
        "project": {"type": "string", "description": "A project on this computer: its id from project.list, or its folder."},
        "undo_token": {"type": "string", "description": "Undo only: the token an earlier link's undo step carries. The unlink is refused if the folder changed since."},
    }, "required": ["project"], "additionalProperties": false})
}

/// `project.unlink_folder`: a local project the caller may touch.
pub(super) fn project_unlink_folder(
    targets: &dyn Targets,
    args: &Map<String, Value>,
) -> Result<WindowCommand, OrchError> {
    let project_id = local_project(targets, args)?;
    let if_rev = match text(args, "undo_token")? {
        None => None,
        Some(token) => redeem_undo(token, &project_id, None).ok_or_else(|| bad(UNKNOWN_TOKEN))?,
    };
    Ok(WindowCommand::UnlinkFolder { project_id, if_rev })
}

/// The id of the local project `project` names: its id, or its folder (`~/` for the home folder).
fn local_project(targets: &dyn Targets, args: &Map<String, Value>) -> Result<String, OrchError> {
    let named = text(args, "project")?
        .map(str::trim)
        .filter(|named| !named.is_empty())
        .ok_or_else(|| bad("project is a project's id from project.list, or its folder."))?;
    let by_id = targets.project(named);
    if by_id.is_ok() || !(named.contains('/') || named.contains('\\') || named.starts_with('~')) {
        return by_id.map(|project| project.id);
    }
    let folder = folder_key(named);
    targets
        .projects()?
        .into_iter()
        .find(|project| folder_key(&project.path) == folder)
        .map(|project| project.id)
        .ok_or_else(|| bad(format!("No project on this computer is in {named}.")))
}

/// A folder as two names of it compare: the home folder for `~`, and no slash at the end.
fn folder_key(folder: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let folder = match folder.strip_prefix('~') {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => format!("{home}{rest}"),
        _ => folder.to_string(),
    };
    let trimmed = folder.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        folder
    } else {
        trimmed.to_string()
    }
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
        // A link goes back to the project the folder was in before, even one no longer listed, or out of every project,
        // unless the folder changed since (`rev`, the revision this change left it at). An undo itself has none: the
        // undo executor keeps no steps for an undo, so a token for one would only take the place of a kept one.
        WindowCommand::LinkFolder {
            project_id,
            restore,
            if_rev,
            ..
        } if result["changed"] == true && !restore && if_rev.is_none() => link_undo(project_id, result),
        WindowCommand::UnlinkFolder { project_id, if_rev } if result["changed"] == true && if_rev.is_none() => {
            link_undo(project_id, result)
        }
        _ => Vec::new(),
    }
}

/// The step that undoes a link or unlink of `project_id`, from its answer.
fn link_undo(project_id: &str, result: &Value) -> Vec<Step> {
    let rev = result["rev"].as_u64();
    match result["was"].as_str() {
        Some(was) => vec![Step {
            id: "project.link_folder",
            args: json!({"project": project_id, "gateway_project": was, "undo_token": issue_undo(project_id, Some(was), rev)}),
        }],
        None => vec![Step {
            id: "project.unlink_folder",
            args: json!({"project": project_id, "undo_token": issue_undo(project_id, None, rev)}),
        }],
    }
}

/// What the store keeps of a window's change, written before the action answers. The window's own links reach the store
/// later, through another queue, so each write carries the revision the window's groups file gave the folder's pick or
/// drop (`rev` in the answer), and the newer one wins in either order ([`crate::project_links`]). An unlinked folder
/// stops being its project's copy here ([`crate::project_links::own_copy`]): the window's next links leave out its
/// pick, but the store keeps a pick until told to drop it.
///
/// A write with a revision runs even when the window changed nothing: the same write again changes nothing, so a call
/// sent again after a store write failed puts the store right. An answer with no revision (an app from before
/// revisions) is written only when it changed something, at revision 0, by time.
fn keep(workbench: &Workbench, command: &WindowCommand, result: &Value) -> Result<(), OrchError> {
    let rev = result["rev"].as_i64().unwrap_or(0);
    let Some(scope) = result["scope"]
        .as_str()
        .filter(|_| result["changed"] == true || rev > 0)
    else {
        return Ok(());
    };
    match command {
        WindowCommand::UnlinkFolder { project_id, .. } => {
            workbench
                .store()
                .drop_manual_link(scope, project_id, rev, crate::now_ms())?;
        }
        WindowCommand::LinkFolder {
            project_id,
            gateway_project_id,
            ..
        } => {
            if let Some(repo_key) = result["repo_key"].as_str() {
                let link = crate::project_links::ProjectLink {
                    gateway_project_id: gateway_project_id.clone(),
                    repo_key: repo_key.to_string(),
                    local_project_id: project_id.clone(),
                    manual: true,
                    linked_at: crate::now_ms(),
                    rev,
                };
                workbench.store().put_manual_link(scope, &link)?;
            }
        }
        _ => {}
    }
    Ok(())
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
    keep(workbench, &command, &result)?;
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

    /// Projects `web` in /src/web and `api` in /src/api; `secret` is one the caller may not touch.
    struct Folders;

    impl Targets for Folders {
        fn session(&self, _: &str) -> Result<crate::store::ThreadRecord, OrchError> {
            Err(bad("no sessions"))
        }
        fn sessions(&self) -> Result<Vec<crate::store::ThreadRecord>, OrchError> {
            Ok(Vec::new())
        }
        fn project(&self, id: &str) -> Result<crate::event::Project, OrchError> {
            match id {
                "secret" => Err(OrchError::new(OrchCode::NotYourSession, "not yours")),
                _ => self
                    .projects()?
                    .into_iter()
                    .find(|project| project.id == id)
                    .ok_or_else(|| bad(format!("No project has the id {id}."))),
            }
        }
        fn projects(&self) -> Result<Vec<crate::event::Project>, OrchError> {
            let project = |id: &str| {
                serde_json::from_value(json!({"id": id, "name": id, "path": format!("/src/{id}"), "addedAt": 0}))
                    .expect("a project")
            };
            Ok(vec![project("web"), project("api")])
        }
    }

    fn link(args: Value) -> Result<WindowCommand, OrchError> {
        let Value::Object(args) = args else { unreachable!() };
        project_link_folder(&Folders, &args)
    }

    fn unlink(args: Value) -> Result<WindowCommand, OrchError> {
        let Value::Object(args) = args else { unreachable!() };
        project_unlink_folder(&Folders, &args)
    }

    #[test]
    fn a_link_names_a_local_project_by_id_or_folder_and_a_gateway_project() {
        let to = |project_id: &str| WindowCommand::LinkFolder {
            project_id: project_id.into(),
            gateway_project_id: "prj_1".into(),
            restore: false,
            if_rev: None,
        };
        assert_eq!(
            link(json!({"project": "web", "gateway_project": " prj_1 "})),
            Ok(to("web"))
        );
        assert_eq!(
            link(json!({"project": "/src/api/", "gateway_project": "prj_1"})),
            Ok(to("api"))
        );
        assert_eq!(
            unlink(json!({"project": "/src/web"})),
            Ok(WindowCommand::UnlinkFolder {
                project_id: "web".into(),
                if_rev: None,
            })
        );
        assert_eq!(
            unlink(json!({"project": "web", "undo_token": "made-up"})).map_err(|error| error.code),
            Err(OrchCode::BadInput)
        );
        let refused = |args: Value| link(args).map_err(|error| error.code);
        // A project the caller may not touch stays refused as such.
        assert_eq!(
            refused(json!({"project": "secret", "gateway_project": "prj_1"})),
            Err(OrchCode::NotYourSession)
        );
        for odd in [
            json!({"gateway_project": "prj_1"}),
            json!({"project": "nope", "gateway_project": "prj_1"}),
            json!({"project": "/src/other", "gateway_project": "prj_1"}),
            json!({"project": "web"}),
            json!({"project": "web", "gateway_project": "prj 1"}),
            json!({"project": "web", "gateway_project": 7}),
            // A caller can't skip the list check with a token it made up (D145).
            json!({"project": "web", "gateway_project": "prj_1", "undo_token": "made-up"}),
        ] {
            assert_eq!(refused(odd.clone()), Err(OrchCode::BadInput), "{odd}");
        }
        // Nor by naming restore: the window still checks the list.
        assert_eq!(
            link(json!({"project": "web", "gateway_project": "prj_1", "restore": true})).ok(),
            Some(to("web"))
        );
    }

    #[test]
    fn a_link_undoes_to_the_project_the_folder_was_in() {
        let linked = WindowCommand::LinkFolder {
            project_id: "web".into(),
            gateway_project_id: "prj_2".into(),
            restore: false,
            if_rev: None,
        };
        let unlinked = WindowCommand::UnlinkFolder {
            project_id: "web".into(),
            if_rev: None,
        };
        // Out of every project: the unlink carries a token too, for the revision the link left the folder at.
        let steps = undo_of(&linked, &json!({"changed": true, "was": null, "rev": 7}));
        assert_eq!((steps.len(), steps[0].id), (1, "project.unlink_folder"));
        assert_eq!(steps[0].args["project"], "web");
        assert_eq!(
            unlink(steps[0].args.clone()),
            Ok(WindowCommand::UnlinkFolder {
                project_id: "web".into(),
                if_rev: Some(7),
            })
        );
        // Going back to a project carries a token: it restores once, only that folder and project.
        let back = |command: &WindowCommand, was: &str| {
            let steps = undo_of(command, &json!({"changed": true, "was": was}));
            assert_eq!((steps.len(), steps[0].id), (1, "project.link_folder"));
            assert_eq!(
                (&steps[0].args["project"], &steps[0].args["gateway_project"]),
                (&json!("web"), &json!(was))
            );
            steps[0].args.clone()
        };
        let args = back(&linked, "prj_1");
        let mut other = args.clone();
        other["gateway_project"] = json!("prj_9");
        assert_eq!(link(other).map_err(|error| error.code), Err(OrchCode::BadInput));
        assert_eq!(
            link(args.clone()),
            Ok(WindowCommand::LinkFolder {
                project_id: "web".into(),
                gateway_project_id: "prj_1".into(),
                restore: true,
                if_rev: None,
            })
        );
        assert_eq!(
            link(args).map_err(|error| error.code),
            Err(OrchCode::BadInput),
            "used up"
        );
        assert!(link(back(&unlinked, "prj_2")).is_ok_and(|command| command
            == WindowCommand::LinkFolder {
                project_id: "web".into(),
                gateway_project_id: "prj_2".into(),
                restore: true,
                if_rev: None,
            }));
        // The revision the change left the folder at goes with the undo: the window refuses it once the folder moved.
        let steps = undo_of(&unlinked, &json!({"changed": true, "was": "prj_2", "rev": 9}));
        assert_eq!(
            link(steps[0].args.clone()),
            Ok(WindowCommand::LinkFolder {
                project_id: "web".into(),
                gateway_project_id: "prj_2".into(),
                restore: true,
                if_rev: Some(9),
            })
        );
        assert!(undo_of(&linked, &json!({"changed": false, "was": "prj_2"})).is_empty());
        let sent = serde_json::to_value(&linked).expect("encodes");
        assert_eq!(sent["command"], "link_folder");
        assert!(
            sent.get("if_rev").is_none(),
            "an app from before if_rev reads the command as it did"
        );
        assert_eq!(serde_json::from_value::<WindowCommand>(sent).ok(), Some(linked));
        // An undo's own answer gives no step: the undo executor keeps none for it, so a token would go unused.
        for undo in [
            WindowCommand::LinkFolder {
                project_id: "web".into(),
                gateway_project_id: "prj_2".into(),
                restore: true,
                if_rev: Some(9),
            },
            WindowCommand::UnlinkFolder {
                project_id: "web".into(),
                if_rev: Some(9),
            },
        ] {
            assert!(undo_of(&undo, &json!({"changed": true, "was": "prj_1", "rev": 10})).is_empty());
        }
    }

    /// D167 (#2093 major 3): an undo used up keeps the other tokens in the order given, so a full list still drops its
    /// oldest, not the newest.
    #[test]
    fn a_used_undo_token_keeps_the_others_in_order() {
        let token = |n: usize| UndoToken {
            token: format!("t{n}"),
            local: format!("l{n}"),
            gateway: None,
            rev: Some(n as u64),
            at: std::time::Instant::now(),
        };
        let mut tokens = Vec::new();
        for n in 0..super::super::undo::MAX_KEPT {
            keep_token(&mut tokens, token(n));
        }
        assert_eq!(take_token(&mut tokens, "t0", "l0", None), Some(Some(0)));
        let newest = super::super::undo::MAX_KEPT - 1;
        keep_token(&mut tokens, token(newest + 1));
        keep_token(&mut tokens, token(newest + 2));
        let newest_name = format!("t{newest}");
        assert!(
            tokens.iter().any(|kept| kept.token == newest_name),
            "the newest token before the undo is still kept"
        );
        assert!(!tokens.iter().any(|kept| kept.token == "t1"), "the oldest went");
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
