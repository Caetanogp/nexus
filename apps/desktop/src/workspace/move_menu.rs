//! Where an open Code session runs, and its Move page. The top bar draws no chip for it: the title's menu has "Move to…"
//! with where it runs as its hint, and a cloud session's Cloud panel has Move too. Both open the session menu's Move
//! page (`MenuPage::MoveMachine`).
//!
//! Move lists this computer, the person's servers and Cloud, with a check on where the session runs now. A running
//! session cannot change machine, so each other row is "New session on …": the new session form, with that machine
//! picked as its own "Runs on" menu picks it, on the same repository when that machine has a copy of it.
//!
//! The rows, where a session runs and the copy to open are plain functions here; the session menu draws them and the
//! top bar acts on them (`code_title.rs`).

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::code::{CodeProject, THIS_COMPUTER};
use crate::i18n::tr;
use crate::palette::Palette;
use crate::workspace::Workspace;
use crate::workspace::code_dock::{menu_row, menu_row_still};
use crate::workspace::repo_groups::repo_key;

/// Where a session runs, or where a new one would.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum RunsOn {
    Here,
    /// One of the person's servers, by id.
    Server(String),
    Cloud,
}

impl RunsOn {
    /// The server's id, or None for this computer and the cloud.
    pub(in crate::workspace) fn server(&self) -> Option<&str> {
        match self {
            RunsOn::Server(id) => Some(id),
            RunsOn::Here | RunsOn::Cloud => None,
        }
    }
}

/// Where a session on `machine` runs: a cloud machine, a known server, else this computer, as the title menu
/// reads it (`code_title::runs_on`).
pub(in crate::workspace) fn runs_on(
    machine: Option<&str>,
    is_cloud: impl Fn(&str) -> bool,
    is_server: impl Fn(&str) -> bool,
) -> RunsOn {
    match machine {
        Some(machine) if is_cloud(machine) => RunsOn::Cloud,
        Some(machine) if is_server(machine) => RunsOn::Server(machine.to_string()),
        _ => RunsOn::Here,
    }
}

/// A server as the Move menu lists it.
pub(in crate::workspace) struct ServerPlace<'a> {
    pub id: &'a str,
    pub name: &'a str,
    /// Its status and address: "Connected · build-box".
    pub hint: String,
}

/// One row of the Move menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workspace) struct MoveRow {
    pub key: String,
    pub name: String,
    pub hint: Option<String>,
    /// Where a new session from this row runs.
    pub target: RunsOn,
    /// Where the session runs now: the row has the check, and no action.
    pub current: bool,
}

/// The Move menu's rows: this computer, each server, then Cloud, as the new session's "Runs on" menu orders them.
pub(in crate::workspace) fn move_rows(runs_on: &RunsOn, servers: &[ServerPlace]) -> Vec<MoveRow> {
    let row = |key: String, name: &str, hint: Option<String>, target: RunsOn| MoveRow {
        key,
        name: name.to_string(),
        hint,
        current: target == *runs_on,
        target,
    };
    let here = row("here".into(), THIS_COMPUTER, None, RunsOn::Here);
    let servers = servers.iter().map(|server| {
        row(
            format!("server-{}", server.id),
            server.name,
            Some(server.hint.clone()),
            RunsOn::Server(server.id.to_string()),
        )
    });
    let cloud = row("cloud".into(), crate::machines::CLOUD, None, RunsOn::Cloud);
    std::iter::once(here)
        .chain(servers)
        .chain(std::iter::once(cloud))
        .collect()
}

/// The project on `machine` (None: this computer) that works on repository `repo` (`repo_groups::repo_key`): where a
/// new session on that machine opens, so it keeps the session's repository.
pub(in crate::workspace) fn copy_on(
    projects: &[CodeProject],
    repo: Option<&str>,
    machine: Option<&str>,
) -> Option<String> {
    let repo = repo?;
    projects
        .iter()
        .find(|project| project.machine.as_deref() == machine && repo_key(&project.remotes).as_deref() == Some(repo))
        .map(|project| project.id.clone())
}

/// Where the session runs now, as the Move rows name it: the title menu's "Move to…" row says it as its hint.
pub(in crate::workspace) fn current_place(rows: &[MoveRow]) -> Option<&str> {
    rows.iter().find(|row| row.current).map(|row| row.name.as_str())
}

/// The Move rows in the session menu's Move page: where the session runs now, checked; each other machine as "New
/// session on …". `pick` starts a new session on a row's machine.
pub(in crate::workspace) fn move_row_views(
    rows: Vec<MoveRow>,
    pick: Rc<dyn Fn(&mut Workspace, RunsOn, &mut Window, &mut Context<Workspace>)>,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> Vec<AnyElement> {
    rows.into_iter()
        .map(|row| {
            let id = SharedString::from(format!("move-{}", row.key));
            let hint = row.hint.map(SharedString::from);
            if row.current {
                return menu_row_still(id, row.name.into(), hint, true, palette).into_any_element();
            }
            let label: SharedString = tr("New session on {machine}").replace("{machine}", &row.name).into();
            let pick = pick.clone();
            let target = row.target;
            menu_row(id, label, hint, false, palette)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    pick(this, target.clone(), window, cx);
                }))
                .into_any_element()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{MoveRow, RunsOn, ServerPlace, copy_on, current_place, move_rows, runs_on};
    use crate::code::{CodeProject, THIS_COMPUTER};

    fn servers() -> Vec<ServerPlace<'static>> {
        vec![
            ServerPlace {
                id: "m_box",
                name: "build-box",
                hint: "Connected · build-box".into(),
            },
            ServerPlace {
                id: "m_gpu",
                name: "gpu",
                hint: "Offline · gpu".into(),
            },
        ]
    }

    fn current(rows: &[MoveRow]) -> Vec<&str> {
        rows.iter()
            .filter(|row| row.current)
            .map(|row| row.key.as_str())
            .collect()
    }

    fn project(id: &str, machine: Option<&str>, remote: &str) -> CodeProject {
        CodeProject {
            id: id.into(),
            name: id.into(),
            branch: None,
            pinned: false,
            remotes: vec![remote.into()],
            sessions: Vec::new(),
            machine: machine.map(String::from),
            added_at: 0,
            empty_workspace: false,
        }
    }

    #[test]
    fn move_lists_this_computer_then_the_servers_then_cloud() {
        let rows = move_rows(&RunsOn::Here, &servers());
        let keys: Vec<&str> = rows.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys, ["here", "server-m_box", "server-m_gpu", "cloud"]);
        assert_eq!(rows[1].hint.as_deref(), Some("Connected · build-box"));
        assert_eq!(rows[1].target, RunsOn::Server("m_box".into()));
    }

    #[test]
    fn the_check_is_on_where_it_runs_now_and_only_there() {
        assert_eq!(current(&move_rows(&RunsOn::Here, &servers())), ["here"]);
        assert_eq!(
            current(&move_rows(&RunsOn::Server("m_gpu".into()), &servers())),
            ["server-m_gpu"]
        );
        assert_eq!(current(&move_rows(&RunsOn::Cloud, &servers())), ["cloud"]);
    }

    #[test]
    fn the_title_menu_names_where_it_runs_now() {
        assert_eq!(
            current_place(&move_rows(&RunsOn::Here, &servers())),
            Some(THIS_COMPUTER)
        );
        assert_eq!(
            current_place(&move_rows(&RunsOn::Server("m_gpu".into()), &servers())),
            Some("gpu")
        );
        assert_eq!(current_place(&move_rows(&RunsOn::Cloud, &[])), Some("Cloud"));
    }

    #[test]
    fn with_no_servers_move_still_offers_this_computer_and_cloud() {
        let rows = move_rows(&RunsOn::Cloud, &[]);
        let keys: Vec<&str> = rows.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys, ["here", "cloud"]);
    }

    #[test]
    fn a_session_runs_on_its_cloud_machine_or_server_else_here() {
        let cloud = |machine: &str| machine == "c_1";
        let server = |machine: &str| machine == "m_box";
        assert_eq!(runs_on(Some("c_1"), cloud, server), RunsOn::Cloud);
        assert_eq!(runs_on(Some("m_box"), cloud, server), RunsOn::Server("m_box".into()));
        assert_eq!(runs_on(None, cloud, server), RunsOn::Here);
        // A machine this app no longer knows reads as this computer, as the top bar's place does.
        assert_eq!(runs_on(Some("m_gone"), cloud, server), RunsOn::Here);
    }

    #[test]
    fn a_new_session_opens_on_the_same_repository_there_when_it_has_a_copy() {
        let projects = [
            project("here-app", None, "https://github.com/acme/app.git"),
            project("box-other", Some("m_box"), "https://github.com/acme/other.git"),
            project("box-app", Some("m_box"), "git@github.com:acme/app.git"),
        ];
        let repo = Some("github.com/acme/app");
        assert_eq!(copy_on(&projects, repo, Some("m_box")).as_deref(), Some("box-app"));
        assert_eq!(copy_on(&projects, repo, None).as_deref(), Some("here-app"));
        // No copy there, or no repository: the form picks the machine's own way (`run_on`).
        assert_eq!(copy_on(&projects, repo, Some("m_gpu")), None);
        assert_eq!(copy_on(&projects, None, None), None);
    }
}
