//! Project settings › This computer (design `pag_8x0WthVvlrT8`, board S5): what the page shows of this computer, and
//! the changes it asks the window to make. It is the person's own, admin or not: the project's copy here (its folder
//! and which repositories are cloned in it), where its new sessions run, whether agents trust the folder, its shared
//! memory, and how the sidebar shows it. The page reads a [`Here`] from the window as it draws; each change goes back
//! through one method here.

use std::path::PathBuf;

use gpui_kit::*;
use nexus_agent_memory::Sharing;

use super::Workspace;
use super::cloud_default::{RunDefault, Why, default_for};
use crate::models::project_store::{SetupStatus, remotes_key};

/// One repository of the project, as this computer has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct HereRepo {
    pub full_name: String,
    /// Where it is in the folder: its own folder's name, or "." when the folder is that repository.
    pub dir: String,
    pub cloned: bool,
}

/// Where the project's new sessions run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RunsHere {
    /// They run in the cloud.
    pub cloud: bool,
    /// Why the cloud can't be picked now.
    pub blocked: Option<&'static str>,
}

/// This computer's settings for one project, as the page draws them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Here {
    /// The project's copies here: a Gateway project's own folder (none before it is set up), or the local project.
    pub locals: Vec<String>,
    pub folder: Option<PathBuf>,
    /// A Gateway project's repositories in the folder.
    pub repos: Vec<HereRepo>,
    /// A Gateway project's run place.
    pub runs: Option<RunsHere>,
    /// Whether agents trust the folder; None until read.
    pub trusted: Option<bool>,
    pub trust_saving: bool,
    pub memory: Option<Sharing>,
    pub memory_saving: bool,
    pub pinned: bool,
    /// A Gateway project hidden on this computer; None for a local project.
    pub hidden: Option<bool>,
}

/// The line under New sessions run when the cloud can't be picked.
pub(super) fn cloud_blocked(offline: bool, status: Option<SetupStatus>) -> Option<&'static str> {
    match default_for(offline, status, false) {
        RunDefault::Cloud => None,
        RunDefault::Here(Why::Offline) => Some("Nexus can't be reached, so new sessions run here."),
        RunDefault::Here(_) => Some("In the cloud needs a checked setup. Set it up in Setup."),
    }
}

/// Where each of `repos` (`owner/name`, with its key) is in `folder`: its own folder inside it, or the folder itself
/// when its remote is that repository (`folder_key`).
pub(super) fn repos_in(
    folder: Option<&std::path::Path>,
    folder_key: Option<&str>,
    repos: &[(String, String)],
) -> Vec<HereRepo> {
    repos
        .iter()
        .map(|(key, full_name)| {
            if folder_key == Some(key.as_str()) {
                return HereRepo {
                    full_name: full_name.clone(),
                    dir: ".".into(),
                    cloned: true,
                };
            }
            let dir = full_name.rsplit('/').next().unwrap_or(full_name).to_string();
            let cloned = folder.is_some_and(|folder| folder.join(&dir).join(".git").exists());
            HereRepo {
                full_name: full_name.clone(),
                dir,
                cloned,
            }
        })
        .collect()
}

/// The copies here of the page's project: Gateway project `gateway`'s own folder, else local project `row`.
fn locals_of(workspace: &Workspace, row: &str, gateway: Option<&str>) -> Vec<String> {
    match gateway {
        Some(id) => workspace
            .projects
            .iter()
            .filter(|project| project.machine.is_none())
            .filter(|project| workspace.groups.groups.gateway_link(&project.id) == Some(id))
            .map(|project| project.id.clone())
            .collect(),
        None => vec![row.to_string()],
    }
}

/// The page reads and changes this computer's settings through these. They take the window explicitly: the state
/// they touch (projects, groups, trust) is the window's.
impl Here {
    /// This computer's settings for the page's project.
    pub(super) fn of(workspace: &Workspace, row: &str, gateway: Option<&str>, cx: &App) -> Here {
        let locals = locals_of(workspace, row, gateway);
        let first = locals.first();
        let folder = first.and_then(|id| workspace.code.as_ref()?.project_folder(id).ok());
        let trust = &workspace.claude_trust;
        let trusted = (!locals.is_empty())
            .then(|| {
                locals
                    .iter()
                    .map(|id| trust.read.get(id).map(|answer| answer.trusted == Some(true)))
                    .collect::<Option<Vec<_>>>()
            })
            .flatten()
            .map(|all| all.iter().all(|trusted| *trusted));
        let mut here = Here {
            trust_saving: locals.iter().any(|id| trust.saving.contains(id)),
            memory: first.and_then(|id| trust.memory.read.get(id).copied()),
            memory_saving: locals.iter().any(|id| trust.memory.saving.contains(id)),
            trusted,
            folder,
            locals: locals.clone(),
            ..Here::default()
        };
        match gateway {
            Some(id) => {
                let mode = workspace.org_scope.projects_mode.read(cx);
                let project = mode
                    .gateway_projects()
                    .and_then(|listed| listed.projects.iter().find(|project| project.id == id));
                let repos: Vec<(String, String)> = project
                    .map(|project| {
                        project
                            .repos
                            .iter()
                            .map(|repo| (repo.key.clone(), repo.full_name.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                let folder_key = first
                    .and_then(|local| workspace.projects.iter().find(|project| &project.id == local))
                    .and_then(|project| remotes_key(&project.remotes));
                here.repos = repos_in(here.folder.as_deref(), folder_key.as_deref(), &repos);
                let status = mode
                    .setup_of(id)
                    .and_then(|setup| setup.status)
                    .or_else(|| project.and_then(|project| project.setup));
                let blocked = cloud_blocked(mode.offline(), status);
                here.runs = Some(RunsHere {
                    cloud: blocked.is_none() && !workspace.groups.groups.runs_here(id),
                    blocked,
                });
                here.pinned = workspace.groups.groups.gateway_pin(id).unwrap_or(false);
                here.hidden = Some(workspace.groups.groups.gateway_hidden(id));
            }
            None => {
                here.pinned = workspace
                    .projects
                    .iter()
                    .find(|project| project.id == row)
                    .is_some_and(|project| project.pinned);
            }
        }
        here
    }

    /// Read trust and memory for the page's project, as This computer opens.
    pub(super) fn read(workspace: &mut Workspace, row: &str, gateway: Option<&str>, cx: &mut Context<Workspace>) {
        for id in locals_of(workspace, row, gateway) {
            workspace.read_project_trust(id.clone(), cx);
            workspace.read_project_memory(&id, cx);
        }
    }

    pub(super) fn set_trust(
        workspace: &mut Workspace,
        row: &str,
        gateway: Option<&str>,
        trusted: bool,
        cx: &mut Context<Workspace>,
    ) {
        let locals = locals_of(workspace, row, gateway);
        if locals.iter().any(|id| workspace.claude_trust.saving.contains(id)) {
            return;
        }
        let targets: Vec<_> = locals
            .iter()
            .filter_map(|id| workspace.runs(id).map(|runs| (id.clone(), runs)))
            .collect();
        if targets.len() != locals.len() || targets.is_empty() {
            workspace.refuse_read_only(cx);
            cx.notify();
            return;
        }
        workspace.save_project_trust(targets, trusted, false, cx);
        cx.notify();
    }

    pub(super) fn set_memory(
        workspace: &mut Workspace,
        row: &str,
        gateway: Option<&str>,
        sharing: Sharing,
        cx: &mut Context<Workspace>,
    ) {
        let locals = locals_of(workspace, row, gateway);
        workspace.save_project_memory(&locals, sharing, cx);
    }

    /// New sessions of Gateway project `id` run in the cloud (`cloud`) or here.
    pub(super) fn set_runs(workspace: &mut Workspace, id: &str, cloud: bool, cx: &mut Context<Workspace>) {
        if workspace.groups.groups.set_runs_here(id, !cloud) {
            workspace.save_groups();
        }
        cx.notify();
    }

    pub(super) fn set_pinned(
        workspace: &mut Workspace,
        row: &str,
        gateway: Option<&str>,
        pinned: bool,
        cx: &mut Context<Workspace>,
    ) {
        match gateway {
            Some(id) => workspace.pin_gateway_project(id, pinned, cx),
            None => workspace.update_project(row.to_string(), Some(pinned), None, cx),
        }
    }

    /// Show the folder in the system's file manager.
    pub(super) fn reveal(workspace: &Workspace, row: &str, gateway: Option<&str>, cx: &App) {
        let locals = locals_of(workspace, row, gateway);
        if let Some(folder) = locals
            .first()
            .and_then(|id| workspace.code.as_ref()?.project_folder(id).ok())
        {
            cx.reveal_path(&folder);
        }
    }

    /// Change…: another folder becomes Gateway project `id`'s copy here. Its old folder stays on disk, out of the
    /// project.
    pub(super) fn change_folder(id: &str, cx: &mut Context<Workspace>) {
        let picked = super::project_dialog::pick_project_folder(cx);
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let Ok(Some(folder)) = picked.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let Some(runner) = &this.runner else {
                    this.refuse_read_only(cx);
                    return;
                };
                runner.add_project(folder, Some(cx.entity_id()));
                this.groups.link_next_added = Some(id);
                cx.notify();
            });
        })
        .detach();
    }

    /// Set up Gateway project `id` here, or clone the repositories its folder lacks.
    pub(super) fn clone_from_page(
        workspace: &mut Workspace,
        row: &str,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let mode = workspace.org_scope.projects_mode.read(cx);
        let Some(project) = mode
            .gateway_projects()
            .and_then(|listed| listed.projects.iter().find(|project| project.id == id))
            .cloned()
        else {
            return;
        };
        let name = mode.name_of(&project);
        let here = Here::of(workspace, row, Some(id), cx);
        match here.folder {
            None => super::project_clone_here::CloneHere::open(workspace, &project, name, None, window, cx),
            Some(folder) => {
                let missing: Vec<String> = here
                    .repos
                    .iter()
                    .filter(|repo| !repo.cloned)
                    .map(|repo| repo.full_name.clone())
                    .collect();
                super::project_clone_here::CloneHere::open_missing(
                    workspace, &project, name, folder, &missing, window, cx,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SetupStatus, cloud_blocked, repos_in};

    #[test]
    fn a_repository_is_cloned_when_its_folder_is_a_git_checkout_or_the_folder_is_it() {
        let folder = std::env::temp_dir().join(format!("nexus-here-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("web/.git")).unwrap();
        std::fs::create_dir_all(folder.join("api")).unwrap();
        let repos = [
            ("github.com/acme/web".to_string(), "acme/web".to_string()),
            ("github.com/acme/api".to_string(), "acme/api".to_string()),
            ("github.com/acme/root".to_string(), "acme/root".to_string()),
        ];
        let here = repos_in(Some(&folder), Some("github.com/acme/root"), &repos);
        let shown: Vec<(&str, bool)> = here.iter().map(|repo| (repo.dir.as_str(), repo.cloned)).collect();
        // An empty folder of the same name is not a clone.
        assert_eq!(shown, [("web", true), ("api", false), (".", true)]);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_cloud_waits_for_a_checked_setup_and_the_gateway() {
        assert_eq!(cloud_blocked(false, Some(SetupStatus::Ok)), None);
        assert!(cloud_blocked(false, None).unwrap().contains("checked setup"));
        assert!(cloud_blocked(false, Some(SetupStatus::Failed)).is_some());
        assert!(
            cloud_blocked(true, Some(SetupStatus::Ok))
                .unwrap()
                .contains("can't be reached")
        );
    }
}
