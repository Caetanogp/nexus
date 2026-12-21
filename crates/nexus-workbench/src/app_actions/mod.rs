//! The catalog of actions an agent may take on the Nexus app: archive or pin a session, pin or archive a project, list
//! them. Each entry has a stable id (`session.archive`), a one-line summary, a JSON schema for its arguments, a risk
//! [`Tier`] and where it runs ([`Runs`]). Agents reach it through two tools, `find_app_action` and `do_app_action`, so
//! the context an agent pays for stays the same as the catalog grows.
//!
//! A store-backed action calls the same [`Workbench`] function as the app's own `wb_*` command, so the sidebar
//! updates through the usual event. Each change returns the steps that undo it ([`Outcome::undo`]).
//!
//! Who may act on what is not decided here: a runner finds each target through [`Targets`], which refuses what the
//! caller may not touch.
//!
//! A change's undo steps stay for a while under a token ([`undo`]): the agent gets the token, the person an Undo
//! notice, and `app.undo` replays the steps.
//!
//! A Confirm-tier action asks the person first, on a card in the calling session ([`confirm`]).
//!
//! A window-backed action runs in a Nexus window ([`window`]); with none open it is refused with `ui_unavailable`.
//!
//! Agents read and change only the settings on an allowlist ([`settings`]), in a window too.

pub mod acp_setup;
mod confirm;
mod outside;
mod owned;
pub mod settings;
pub mod setup_rights;
mod store;
mod undo;
pub mod window;

use serde_json::{Map, Value, json};

use crate::Workbench;
use crate::event::Project;
use crate::linked::{OrchCode, OrchError};
use crate::store::ThreadRecord;
pub(crate) use confirm::Requests;
pub use confirm::{ActionRequest, MAX_WAITING, mcp};
pub use owned::Owned;
pub(crate) use undo::Undos;
pub use undo::{Notice, UNDO, done_text};
pub use window::{WindowCall, WindowCommand, WindowRun};

/// The most sessions or projects one call may change.
pub const MAX_ITEMS: usize = 20;

/// What an action risks, which decides whether it runs, asks first or is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// Changes nothing. Runs in every mode.
    Read,
    /// Changes what the person can undo at once. Runs without asking, except in Plan mode.
    Reversible,
    /// Hard to undo. The person confirms each call.
    Confirm,
}

impl Tier {
    pub fn label(self) -> &'static str {
        match self {
            Tier::Read => "read",
            Tier::Reversible => "reversible",
            Tier::Confirm => "confirm",
        }
    }
}

/// A store-backed runner: the workbench, how to find targets, and the call's arguments.
pub type StoreRun = fn(&Workbench, &dyn Targets, &Map<String, Value>) -> Result<Outcome, OrchError>;

/// Where an action runs.
#[derive(Clone, Copy)]
pub enum Runs {
    /// In the process that owns the session store, with no window needed.
    Store(StoreRun),
    /// In a Nexus window: the runner checks the call and answers the command the window runs ([`window`]).
    Window(WindowRun),
    /// Replays the undo steps an earlier change kept ([`Workbench::undo_app_action`]): it needs the calling session,
    /// so the tool runs it, not [`run_store`].
    Undo,
    /// A disabled settings proposal or its status, scoped to a direct Desktop run.
    Mcp(mcp::Action),
    /// Local custom ACP help, proposal or review status.
    AcpSetup(acp_setup::Action),
}

/// One entry in the catalog.
pub struct Action {
    /// Stable: agents, the palette and shortcuts name the action by it.
    pub id: &'static str,
    /// One line an agent reads to choose the action.
    pub summary: &'static str,
    /// The JSON schema of its arguments.
    pub args: fn() -> Value,
    pub tier: Tier,
    pub runs: Runs,
    /// How the person's own surfaces show it: the palette's row and the shortcut. None: agents and the CLI only.
    pub ui: Option<Ui>,
}

/// An action as the desktop's palette and keyboard shortcuts show it, so they read one list with the agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ui {
    /// The palette row's title: "Toggle workbench".
    pub title: &'static str,
    /// More words the palette matches.
    pub keywords: &'static str,
    /// The palette group its row joins when it runs with no arguments: "Workbench".
    pub group: &'static str,
    /// The keyboard shortcut that runs it: its id in `settings.json`'s `shortcuts` (the Nexus app's table), which
    /// keeps a person's own key. None: no shortcut.
    pub shortcut: Option<&'static str>,
}

impl Ui {
    const fn row(title: &'static str, keywords: &'static str, group: &'static str) -> Option<Ui> {
        Some(Ui {
            title,
            keywords,
            group,
            shortcut: None,
        })
    }

    const fn keyed(
        title: &'static str,
        keywords: &'static str,
        group: &'static str,
        shortcut: &'static str,
    ) -> Option<Ui> {
        Some(Ui {
            title,
            keywords,
            group,
            shortcut: Some(shortcut),
        })
    }
}

impl Action {
    /// What `find_app_action` lists for this action.
    pub fn describe(&self) -> Value {
        describe_action(self.id, self.summary, self.tier, (self.args)())
    }
}

pub(crate) fn describe_action(id: &str, summary: &str, tier: Tier, args: Value) -> Value {
    json!({"id": id, "summary": summary, "tier": tier.label(), "args": args})
}

/// A call to an action: its id and arguments. An undo is a list of these.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub id: &'static str,
    pub args: Value,
}

/// What an action did, and the steps that put things back. A read, or a change that changed nothing, has no undo.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub result: Value,
    pub undo: Vec<Step>,
}

/// How a runner finds the sessions and projects it acts on. Each lookup refuses a target the caller may not touch.
pub trait Targets {
    fn session(&self, id: &str) -> Result<ThreadRecord, OrchError>;
    /// Every session the caller may touch.
    fn sessions(&self) -> Result<Vec<ThreadRecord>, OrchError>;
    fn project(&self, id: &str) -> Result<Project, OrchError>;
    fn projects(&self) -> Result<Vec<Project>, OrchError>;
}

/// Every action, in the order `find_app_action` lists them.
pub const CATALOG: &[Action] = &[
    Action {
        id: acp_setup::LIST_PROFILES,
        summary: "List approved custom ACP profiles and show which can launch.",
        args: store::no_args,
        tier: Tier::Read,
        runs: Runs::Store(acp_setup::list_profiles),
        ui: None,
    },
    Action {
        id: acp_setup::HELP,
        summary: "Help set up a custom ACP agent in Desktop. Show configuration examples and review steps.",
        args: store::no_args,
        tier: Tier::Read,
        runs: Runs::AcpSetup(acp_setup::Action::Help),
        ui: None,
    },
    Action {
        id: acp_setup::PROPOSE,
        summary: "Add a custom ACP agent profile. Propose a draft for human review in Desktop.",
        args: acp_setup::Action::proposal_args,
        tier: Tier::Confirm,
        runs: Runs::AcpSetup(acp_setup::Action::Propose),
        ui: None,
    },
    Action {
        id: acp_setup::STATUS,
        summary: "Check the review status of this run's latest custom ACP agent proposal.",
        args: store::no_args,
        tier: Tier::Read,
        runs: Runs::AcpSetup(acp_setup::Action::Status),
        ui: None,
    },
    Action {
        id: mcp::ADD,
        summary: "Add a personal MCP server. Propose a disabled save for Desktop review.",
        args: mcp::Action::add_args,
        tier: Tier::Confirm,
        runs: Runs::Mcp(mcp::Action::Add),
        ui: None,
    },
    Action {
        id: mcp::STATUS,
        summary: "Check a personal MCP setup request. Expired reviews require a new proposal.",
        args: mcp::Action::status_args,
        tier: Tier::Read,
        runs: Runs::Mcp(mcp::Action::Status),
        ui: None,
    },
    Action {
        id: "session.list",
        summary: "List the person's sessions: id, title, project, status. Filter by project or title.",
        args: store::session_list_args,
        tier: Tier::Read,
        runs: Runs::Store(store::session_list),
        ui: None,
    },
    Action {
        id: "project.list",
        summary: "List the person's projects: id, name, folder, pinned, archived.",
        args: store::no_args,
        tier: Tier::Read,
        runs: Runs::Store(store::project_list),
        ui: None,
    },
    Action {
        id: "window.read",
        summary: "Read the person's Nexus window: open session or page, side pane, sidebar, servers and their status.",
        args: window::read_args,
        tier: Tier::Read,
        runs: Runs::Window(window::read),
        ui: None,
    },
    Action {
        id: "setting.get",
        summary: "Read a Nexus setting agents may change, such as the theme. No key lists them, with values.",
        args: settings::get_args,
        tier: Tier::Read,
        runs: Runs::Window(settings::get),
        ui: None,
    },
    Action {
        id: "session.archive",
        summary: "Archive sessions, in any project. The person can restore them.",
        args: store::session_ids_args,
        tier: Tier::Reversible,
        runs: Runs::Store(store::session_archive),
        ui: Ui::keyed("Archive session", "archive hide", "This session", "archive-session"),
    },
    Action {
        id: "session.restore",
        summary: "Bring archived or settled sessions back. Do it before messaging one: they take no messages.",
        args: store::session_ids_args,
        tier: Tier::Reversible,
        runs: Runs::Store(store::session_restore),
        ui: Ui::row("Restore session from the archive", "unarchive restore", "This session"),
    },
    Action {
        id: "session.pin",
        summary: "Pin sessions at the top of their project, or unpin them.",
        args: store::session_pin_args,
        tier: Tier::Reversible,
        runs: Runs::Store(store::session_pin),
        ui: Ui::row("Pin session to the top", "pin top", "This session"),
    },
    Action {
        id: "session.rename",
        summary: "Rename a session.",
        args: store::session_rename_args,
        tier: Tier::Reversible,
        runs: Runs::Store(store::session_rename),
        ui: Ui::keyed("Rename session", "rename title", "This session", "rename-session"),
    },
    Action {
        id: "session.snooze",
        summary: "Snooze sessions out of the list for some minutes, or wake them.",
        args: store::session_snooze_args,
        tier: Tier::Reversible,
        runs: Runs::Store(store::session_snooze),
        ui: Ui::keyed(
            "Snooze session",
            "snooze later remind",
            "This session",
            "snooze-session",
        ),
    },
    Action {
        id: "project.pin",
        summary: "Pin projects at the top of the sidebar, or unpin them.",
        args: store::project_pin_args,
        tier: Tier::Reversible,
        runs: Runs::Store(store::project_pin),
        ui: Ui::row("Pin project", "pin project top", "Actions"),
    },
    Action {
        id: "project.archive",
        summary: "Archive projects. Their sessions, settings and worktrees stay.",
        args: store::project_ids_args,
        tier: Tier::Reversible,
        runs: Runs::Store(store::project_archive),
        ui: None,
    },
    Action {
        id: "project.restore",
        summary: "Bring archived projects back.",
        args: store::project_ids_args,
        tier: Tier::Reversible,
        runs: Runs::Store(store::project_restore),
        ui: None,
    },
    Action {
        id: "project.create",
        summary: "Create a project, with its repositories (owner/name). Setup is optional: it is ready once made.",
        args: window::project_create_args,
        tier: Tier::Reversible,
        runs: Runs::Window(window::project_create),
        ui: None,
    },
    Action {
        id: "project.link_folder",
        summary: "Put a project folder on this computer in a Gateway project, as Import's Link does.",
        args: window::project_link_folder_args,
        tier: Tier::Reversible,
        runs: Runs::Window(window::project_link_folder),
        ui: None,
    },
    Action {
        id: "project.unlink_folder",
        summary: "Take a project folder on this computer out of the Gateway project it is in.",
        args: window::project_unlink_folder_args,
        tier: Tier::Reversible,
        runs: Runs::Window(window::project_unlink_folder),
        ui: None,
    },
    Action {
        id: "project.fold",
        summary: "Fold projects in the sidebar of the person's Nexus window, or unfold them.",
        args: window::project_fold_args,
        tier: Tier::Reversible,
        runs: Runs::Window(window::project_fold),
        ui: None,
    },
    Action {
        id: "session.open",
        summary: "Open a session in the person's Nexus window.",
        args: window::session_open_args,
        tier: Tier::Reversible,
        runs: Runs::Window(window::session_open),
        ui: None,
    },
    Action {
        id: "settings.open",
        summary: "Open Settings in the person's Nexus window at a page or section (computer#servers).",
        args: window::settings_open_args,
        tier: Tier::Reversible,
        runs: Runs::Window(window::settings_open),
        ui: None,
    },
    Action {
        id: "side_pane.toggle",
        summary: "Show, hide or toggle the side pane (workbench) in the person's Nexus window.",
        args: window::side_pane_args,
        tier: Tier::Reversible,
        runs: Runs::Window(window::side_pane),
        ui: Ui::keyed(
            "Toggle workbench",
            "workbench side pane panel show hide",
            "Workbench",
            "toggle-side-pane",
        ),
    },
    Action {
        id: "layout.theme",
        summary: "Arrange the person's Nexus window as Nexus does (default), or as their theme says (on).",
        args: window::theme_layout_args,
        tier: Tier::Reversible,
        runs: Runs::Window(window::theme_layout),
        ui: Ui::row(
            "Reset layout to default",
            "theme layout default reset arrangement",
            "Workbench",
        ),
    },
    Action {
        id: "setting.set",
        summary: "Change a Nexus setting from setting.get, as its Settings control does.",
        args: settings::set_args,
        tier: Tier::Reversible,
        runs: Runs::Window(settings::set),
        ui: None,
    },
    Action {
        id: "session.delete",
        summary: "Delete a session and the worktree Nexus made for it. The person confirms first.",
        args: store::session_id_args,
        tier: Tier::Confirm,
        runs: Runs::Store(store::session_delete),
        ui: Ui::keyed(
            "Delete session…",
            "delete remove trash",
            "This session",
            "delete-session",
        ),
    },
    Action {
        id: UNDO,
        summary: "Undo a change you made, by the undo token do_app_action returned.",
        args: undo_args,
        tier: Tier::Reversible,
        runs: Runs::Undo,
        ui: None,
    },
];

fn undo_args() -> Value {
    json!({"type": "object", "properties": {"token": {"type": "string"}}, "required": ["token"],
        "additionalProperties": false})
}

/// The action with this id.
pub fn action(id: &str) -> Option<&'static Action> {
    CATALOG.iter().find(|action| action.id == id)
}

/// The action keyboard shortcut `shortcut` (its `settings.json` id) runs, if the catalog has it.
pub fn by_shortcut(shortcut: &str) -> Option<&'static Action> {
    CATALOG
        .iter()
        .find(|action| action.ui.is_some_and(|ui| ui.shortcut == Some(shortcut)))
}

/// The actions the palette runs as they are, each a row of its own: a window action the person need not confirm,
/// with no argument to fill in. The others the palette offers through rows that know their targets (the open
/// session, its project).
pub fn bare() -> impl Iterator<Item = (&'static Action, Ui)> {
    CATALOG.iter().filter_map(|action| {
        let ui = action.ui?;
        let required = (action.args)()["required"]
            .as_array()
            .is_some_and(|required| !required.is_empty());
        (matches!(action.runs, Runs::Window(_)) && action.tier != Tier::Confirm && !required).then_some((action, ui))
    })
}

/// The actions that match `query`, best first. A word matches when the id or the summary contains it, ignoring case;
/// a match in the id ranks higher.
/// No query, or one with no words, lists every action.
pub fn find(query: Option<&str>) -> Vec<&'static Action> {
    let query = ActionQuery::new(query);
    let mut scored: Vec<(usize, &Action)> = CATALOG
        .iter()
        .filter_map(|action| query.score(action.id, action.summary).map(|score| (score, action)))
        .collect();
    // Stable: equal scores keep the catalog's order.
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    scored.into_iter().map(|(_, action)| action).collect()
}

pub(crate) struct ActionQuery(Vec<String>);

impl ActionQuery {
    pub(crate) fn new(query: Option<&str>) -> Self {
        Self(
            query
                .unwrap_or_default()
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase)
                .collect(),
        )
    }

    pub(crate) fn score(&self, id: &str, summary: &str) -> Option<usize> {
        if self.0.is_empty() {
            return Some(0);
        }
        let summary = summary.to_lowercase();
        let score = self
            .0
            .iter()
            .map(|word| {
                if id.contains(word.as_str()) {
                    2
                } else {
                    usize::from(summary.contains(word.as_str()))
                }
            })
            .sum::<usize>();
        (score > 0).then_some(score)
    }
}

pub(crate) fn query_arg(args: &Map<String, Value>) -> Result<Option<&str>, OrchError> {
    match args.get("query") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(query)) => Ok(Some(query.as_str())),
        Some(_) => Err(OrchError::new(OrchCode::BadInput, "query is text.")),
    }
}

/// Discover actions available from Outside access.
pub fn find_outside(query: Option<&str>) -> Vec<&'static Action> {
    find(query)
        .into_iter()
        .filter(|action| !matches!(action.runs, Runs::Mcp(_) | Runs::AcpSetup(_)))
        .collect()
}

/// Runs `action` with `args` against the store. The caller has already decided the call may run.
pub fn run_store(
    workbench: &Workbench,
    targets: &dyn Targets,
    action: &Action,
    args: &Value,
) -> Result<Outcome, OrchError> {
    let empty = Map::new();
    let args = match args {
        Value::Object(args) => args,
        Value::Null => &empty,
        _ => return Err(OrchError::new(OrchCode::BadInput, "The arguments are one JSON object.")),
    };
    match action.runs {
        Runs::Store(run) => run(workbench, targets, args),
        Runs::Window(_) => Err(OrchError::new(
            OrchCode::BadInput,
            format!("{} runs in a window, through do_app_action.", action.id),
        )),
        Runs::Mcp(_) | Runs::AcpSetup(_) | Runs::Undo => Err(OrchError::new(
            OrchCode::BadInput,
            format!("{} runs only through do_app_action.", action.id),
        )),
    }
}

/// The arguments as one JSON object: none is an empty one.
pub(crate) fn args_object(args: &Value) -> Result<Map<String, Value>, OrchError> {
    match args {
        Value::Object(args) => Ok(args.clone()),
        Value::Null => Ok(Map::new()),
        _ => Err(OrchError::new(OrchCode::BadInput, "The arguments are one JSON object.")),
    }
}

#[cfg(test)]
mod tests;
