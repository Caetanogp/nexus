//! A window command of a server's or a cloud machine's agent (`do_app_action`), as this build runs it. The machine's
//! host checked the call against its own store, so the command names the machine's sessions and projects. This build
//! runs it only for what it knows on that machine ([`MachineIds`]):
//!
//! - in: a session or project the command names must be one this build read of that machine, else it is refused;
//! - out: a session the window shows goes back by the machine's id, and one of another machine or this computer goes
//!   back without its id. The person's list of servers does not go back.
//!
//! A cloud session this build has not read yet (its machine sleeps) is known by the id Gateway keeps for it: that id
//! maps to the machine's own thread id.

use std::collections::{HashMap, HashSet};

use nexus_workbench::app_actions::{WindowCall, WindowCommand, window};
use nexus_workbench::linked::{OrchCode, OrchError};
use serde_json::Value;

/// What this build knows of one machine: its sessions and projects by their ids there.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct MachineIds {
    pub sessions: HashSet<String>,
    pub projects: HashSet<String>,
    /// This build's id for a session → the machine's: a cloud session shown by Gateway's id before it is read.
    pub aliases: HashMap<String, String>,
}

impl MachineIds {
    /// The machine's id of session `id` as this build names it, when it is on the machine.
    fn on_machine(&self, id: &str) -> Option<String> {
        if self.sessions.contains(id) {
            return Some(id.to_string());
        }
        self.aliases.get(id).cloned()
    }

    /// Whether `id`, the machine's own id, is a session this build knows there.
    fn holds_session(&self, id: &str) -> bool {
        self.sessions.contains(id) || self.aliases.values().any(|thread| thread == id)
    }
}

fn not_here(what: &str, id: &str) -> OrchError {
    OrchError::new(
        OrchCode::NotOwned,
        format!("The Nexus app does not know {what} {id} on this machine. Read the list again, or ask the person."),
    )
}

/// `call` as this build's window runs it, or the reason it is refused. The caller picks the window that shows it; a
/// caller this build does not know on the machine picks none, so the command goes to the window focused last.
pub(super) fn to_app(ids: &MachineIds, call: WindowCall) -> Result<WindowCall, OrchError> {
    let caller = if ids.holds_session(&call.caller) {
        call.caller
    } else {
        String::new()
    };
    let command = match call.command {
        WindowCommand::FoldProjects { project_ids, folded } => {
            if let Some(odd) = project_ids.iter().find(|id| !ids.projects.contains(*id)) {
                return Err(not_here("project", odd));
            }
            WindowCommand::FoldProjects { project_ids, folded }
        }
        WindowCommand::OpenSession { session_id } => {
            if !ids.holds_session(&session_id) {
                return Err(not_here("session", &session_id));
            }
            WindowCommand::OpenSession { session_id }
        }
        // It makes a project for the person's computer or organization, not on this machine.
        WindowCommand::CreateProject { .. } => {
            return Err(OrchError::new(
                OrchCode::BadInput,
                "project.create runs only for a session on the person's own computer, not on this machine.",
            ));
        }
        // It puts a folder on the person's computer in a Gateway project; a machine's project is not one.
        WindowCommand::LinkFolder { .. } | WindowCommand::UnlinkFolder { .. } => {
            return Err(OrchError::new(
                OrchCode::BadInput,
                "project.link_folder and project.unlink_folder run only for a session on the person's own computer, \
                 not on this machine.",
            ));
        }
        command @ (WindowCommand::Read
        | WindowCommand::OpenSettings { .. }
        | WindowCommand::SidePane { .. }
        | WindowCommand::ReadSettings { .. }
        | WindowCommand::SetSetting { .. }
        | WindowCommand::ThemeLayout { .. }) => command,
    };
    Ok(WindowCall { caller, command })
}

/// The window's answer as the machine's agent gets it: a session it shows goes by the machine's id, or without an id
/// when it is not on the machine. The person's servers are left out: a machine's agent does not learn of the others.
pub(super) fn to_machine(ids: &MachineIds, mut answer: Value) -> Value {
    if let Some(fields) = answer.as_object_mut() {
        fields.remove(window::READ_SERVERS);
    }
    if let Some(view) = answer.get_mut("view").and_then(Value::as_object_mut)
        && let Some(id) = view.get("id").and_then(Value::as_str).map(str::to_string)
    {
        match ids.on_machine(&id) {
            Some(theirs) => {
                view.insert("id".into(), Value::String(theirs));
            }
            None => {
                view.remove("id");
                view.insert("elsewhere".into(), Value::Bool(true));
            }
        }
    }
    answer
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn ids() -> MachineIds {
        MachineIds {
            sessions: ["t_1".to_string()].into(),
            projects: ["p_1".to_string()].into(),
            aliases: [("cs_9".to_string(), "t_9".to_string())].into(),
        }
    }

    fn call(caller: &str, command: WindowCommand) -> WindowCall {
        WindowCall {
            caller: caller.into(),
            command,
        }
    }

    #[test]
    fn a_machines_command_names_only_its_own_sessions_and_projects() {
        let open = |id: &str| WindowCommand::OpenSession { session_id: id.into() };
        assert_eq!(to_app(&ids(), call("t_1", open("t_1"))), Ok(call("t_1", open("t_1"))));
        // A cloud session not read yet: its thread id is known from the machine's setting.
        assert_eq!(to_app(&ids(), call("t_9", open("t_9"))), Ok(call("t_9", open("t_9"))));
        let refused = to_app(&ids(), call("t_1", open("t_local"))).expect_err("another computer's");
        assert_eq!(refused.code, OrchCode::NotOwned);
        assert!(refused.message.contains("t_local"));
        let fold = |ids: &[&str]| WindowCommand::FoldProjects {
            project_ids: ids.iter().map(|id| id.to_string()).collect(),
            folded: true,
        };
        assert!(to_app(&ids(), call("t_1", fold(&["p_1"]))).is_ok());
        assert_eq!(
            to_app(&ids(), call("t_1", fold(&["p_1", "p_here"]))).map_err(|error| error.code),
            Err(OrchCode::NotOwned)
        );
    }

    #[test]
    fn an_unknown_caller_picks_no_window_and_a_create_is_refused() {
        assert_eq!(
            to_app(&ids(), call("t_new", WindowCommand::Read)),
            Ok(call("", WindowCommand::Read))
        );
        let side = WindowCommand::SidePane { open: Some(true) };
        assert_eq!(to_app(&ids(), call("t_1", side.clone())), Ok(call("t_1", side)));
        let create = WindowCommand::CreateProject {
            name: "A".into(),
            repos: Vec::new(),
            personal: false,
        };
        assert_eq!(
            to_app(&ids(), call("t_1", create)).map_err(|error| error.code),
            Err(OrchCode::BadInput)
        );
        let link = WindowCommand::LinkFolder {
            project_id: "p_1".into(),
            gateway_project_id: "prj_1".into(),
            restore: false,
            if_rev: None,
        };
        assert_eq!(
            to_app(&ids(), call("t_1", link)).map_err(|error| error.code),
            Err(OrchCode::BadInput),
            "a machine's project is no folder on the person's computer"
        );
    }

    #[test]
    fn the_answer_names_a_shown_session_by_the_machines_id_or_hides_it() {
        let shown = |id: &str| json!({"view": {"kind": "session", "id": id}, "side_pane": true});
        assert_eq!(to_machine(&ids(), shown("t_1")), shown("t_1"));
        assert_eq!(to_machine(&ids(), shown("cs_9")), shown("t_9"));
        assert_eq!(
            to_machine(&ids(), shown("t_local")),
            json!({"view": {"kind": "session", "elsewhere": true}, "side_pane": true})
        );
        let settings = json!({"view": {"kind": "settings", "section": "computer"}});
        assert_eq!(to_machine(&ids(), settings.clone()), settings);
    }

    #[test]
    fn a_machines_agent_does_not_get_the_persons_servers() {
        let read = json!({
            "view": {"kind": "chat"},
            "servers": [{"id": "srv", "name": "build-box", "status": {"state": "closed"}, "busy": 0}],
        });
        assert_eq!(to_machine(&ids(), read), json!({"view": {"kind": "chat"}}));
    }
}
