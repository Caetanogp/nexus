//! Where New session runs, read from the window as one [`RunPlace`]: the machine chip, its icon, the checked row of
//! "Runs on" and the start all come from [`start_project`]. Another session's cloud machine is a place of its own,
//! named by that session, and a new session there always gets its own worktree.

use gpui_kit::App;
use nexus_desktop_new_session::machine_menu::{RunningRow, ServerRow};
use nexus_desktop_new_session::place::RunPlace;
use nexus_desktop_new_session::workspace_menu::WorkspacePick;
use nexus_desktop_ui::i18n::tr;
use nexus_remote::machine::Status;

use super::Workspace;
use super::repo_groups::{cloud_repo_key, repo_key};
use crate::code::CodeProject;
use crate::machines::CloudView;

/// Whether `machine` is a cloud machine: one made for a session, so never a place to start in unasked.
pub(super) fn is_cloud_machine(workspace: &Workspace, machine: &str) -> bool {
    workspace
        .cloud_ui
        .sessions
        .machines()
        .iter()
        .any(|cloud| cloud.id == machine)
        || workspace.machine_source.is_cloud(machine)
}

/// Whether `project` is a checkout on a cloud machine.
pub(super) fn on_cloud_machine(workspace: &Workspace, project: &CodeProject) -> bool {
    project
        .machine
        .as_deref()
        .is_some_and(|machine| is_cloud_machine(workspace, machine))
}

/// The project the new session starts in. None on Cloud, which makes its own machine, and with No project, whatever
/// project was picked before.
pub(super) fn start_project(workspace: &Workspace) -> Option<&CodeProject> {
    let id = start_project_id(workspace)?;
    workspace.projects.iter().find(|project| project.id == id)
}

/// [`start_project`]'s id, for the start itself.
pub(super) fn start_project_id(workspace: &Workspace) -> Option<&str> {
    let plain = workspace.code_form.plain && !workspace.is_local();
    (!plain && !workspace.cloud_ui.on)
        .then_some(workspace.code_form.project.as_deref())
        .flatten()
}

/// Where the new session runs.
pub(super) fn place(workspace: &Workspace, cx: &App) -> RunPlace {
    if workspace.cloud_ui.on {
        return RunPlace::Cloud;
    }
    // A repository with no copy waits for the machine it was picked on.
    let missing_on = || {
        (!workspace.code_form.plain)
            .then(|| workspace.cloud_ui.missing_on(cx))
            .flatten()
    };
    let machine = match start_project(workspace) {
        Some(project) => project.machine.as_deref(),
        None => missing_on(),
    };
    machine.map_or(RunPlace::ThisComputer, |machine| of_machine(workspace, machine))
}

fn of_machine(workspace: &Workspace, machine: &str) -> RunPlace {
    if is_cloud_machine(workspace, machine) {
        return RunPlace::Running {
            machine: machine.into(),
            session: session_title(workspace, machine),
        };
    }
    let server = workspace.servers.iter().find(|server| server.id == machine);
    RunPlace::Server {
        id: machine.into(),
        name: server.map(|server| server.name.clone()).unwrap_or_default(),
    }
}

/// The title of the session cloud machine `machine` was made for; empty while it has none.
fn session_title(workspace: &Workspace, machine: &str) -> String {
    let Some(cloud) = workspace
        .cloud_ui
        .sessions
        .machines()
        .iter()
        .find(|cloud| cloud.id == machine)
    else {
        return String::new();
    };
    workspace
        .projects
        .iter()
        .flat_map(|project| &project.sessions)
        .find(|session| cloud.holds_session(&session.id))
        .map(|session| session.title.clone())
        .filter(|title| !title.is_empty())
        .or_else(|| cloud.info.title.clone())
        .unwrap_or_default()
}

/// Whether the session shares another session's machine, where it always works in a worktree of its own.
pub(super) fn shares_machine(workspace: &Workspace) -> bool {
    start_project(workspace).is_some_and(|project| on_cloud_machine(workspace, project))
}

/// The workspace the session starts with, and the ones the menu offers.
pub(super) fn workspace_picks(workspace: &Workspace) -> (WorkspacePick, Vec<WorkspacePick>) {
    let form = &workspace.code_form;
    // A repository with no commit has nothing to start a worktree from: the project folder is the way in.
    let no_commits = form
        .project
        .as_deref()
        .is_some_and(|project| form.base.no_commits(project));
    let (picked, list) = workspace_picks_on(workspace);
    if no_commits && !shares_machine(workspace) {
        let picked = if picked == WorkspacePick::Worktree {
            WorkspacePick::ProjectFolder
        } else {
            picked
        };
        return (
            picked,
            list.into_iter()
                .filter(|pick| *pick != WorkspacePick::Worktree)
                .collect(),
        );
    }
    (picked, list)
}

fn workspace_picks_on(workspace: &Workspace) -> (WorkspacePick, Vec<WorkspacePick>) {
    let picked = WorkspacePick::of(&workspace.code_form);
    if !shares_machine(workspace) {
        return (picked, WorkspacePick::ALL.to_vec());
    }
    let picked = match picked {
        WorkspacePick::ProjectFolder => WorkspacePick::Worktree,
        picked => picked,
    };
    (picked, vec![WorkspacePick::Worktree, WorkspacePick::Review])
}

/// The picked repository's key and name: the one on Cloud, the one with no copy, or the picked project's.
pub(super) fn picked_repo(workspace: &Workspace, cx: &App) -> Option<(String, String)> {
    if workspace.code_form.plain {
        return None;
    }
    let cloud = if workspace.cloud_ui.on {
        workspace.cloud_ui.repo.as_ref()
    } else {
        workspace.cloud_ui.missing_repo(cx)
    };
    if let Some(repo) = cloud {
        return Some((cloud_repo_key(repo)?, repo.name.clone()));
    }
    let project = start_project(workspace)?;
    Some((repo_key(&project.remotes)?, project.name.clone()))
}

/// The person's servers in "Runs on": each says its status, then that it has the picked repository, or its address.
pub(super) fn server_rows(workspace: &Workspace, cx: &App) -> Vec<ServerRow> {
    let repo = picked_repo(workspace, cx);
    let copy = |server: &str| {
        let (key, name) = repo.as_ref()?;
        workspace
            .projects
            .iter()
            .any(|project| {
                project.machine.as_deref() == Some(server) && repo_key(&project.remotes).as_ref() == Some(key)
            })
            .then(|| tr("has a copy of {project}").replace("{project}", name))
    };
    workspace
        .servers
        .iter()
        .map(|server| ServerRow {
            id: server.id.clone(),
            name: server.name.clone(),
            hint: format!(
                "{} · {}",
                crate::machine_view::status_view(&server.status).label,
                copy(&server.id).unwrap_or_else(|| server.ssh.to_string())
            ),
        })
        .collect()
}

/// The checkout a new session on cloud machine `machine` branches from: the picked repository's, else the first. None
/// on a machine with no git checkout, which has nothing to make a worktree of.
pub(super) fn checkout_on<'a>(workspace: &'a Workspace, machine: &str, cx: &App) -> Option<&'a CodeProject> {
    let wanted = picked_repo(workspace, cx).map(|(key, _)| key);
    let there = || {
        workspace.projects.iter().filter(|project| {
            project.machine.as_deref() == Some(machine) && project.branch.is_some() && !project.empty_workspace
        })
    };
    there()
        .find(|project| wanted.is_some() && repo_key(&project.remotes) == wanted)
        .or_else(|| there().next())
}

/// "Running machines": the cloud machines that answer now and have a checkout.
pub(super) fn running_rows(workspace: &Workspace, cx: &App) -> Vec<RunningRow> {
    let answers = |cloud: &&CloudView| {
        matches!(cloud.status, Status::Connected { .. }) && !crate::cloud::words::is_asleep(&cloud.info)
    };
    workspace
        .cloud_ui
        .sessions
        .machines()
        .iter()
        .filter(answers)
        .filter(|cloud| checkout_on(workspace, &cloud.id, cx).is_some())
        .map(|cloud| RunningRow {
            machine: cloud.id.clone(),
            session: session_title(workspace, &cloud.id),
        })
        .collect()
}

#[cfg(test)]
#[path = "run_place_tests.rs"]
mod tests;
