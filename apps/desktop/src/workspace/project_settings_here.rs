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
use super::new_project::default_project_folder;
use crate::models::project_store::remotes_key;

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
    /// Where Set up clones a Gateway project with no folder here: the app's projects folder, by its name.
    pub clone_to: Option<PathBuf>,
    /// A Gateway project's repositories in the folder.
    pub repos: Vec<HereRepo>,
    /// A Gateway project's run place.
    pub runs: Option<RunsHere>,
    /// Whether agents trust the folder; None until read.
    pub trusted: Option<bool>,
    pub trust_saving: bool,
    pub trust_reading: bool,
    pub memory: Option<Sharing>,
    pub memory_saving: bool,
    pub pinned: bool,
    /// A Gateway project hidden on this computer; None for a local project.
    pub hidden: Option<bool>,
    /// Its set-up dialog, minimized while it clones: what the Folder section shows in place of the two choices.
    pub setting_up: Option<SettingUp>,
}

/// A minimized set-up, as This computer shows it (design `pag_Lylhs3qxxqnE`, board C3).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SettingUp {
    /// "Cloning owner/name", or the setup's step.
    pub now: String,
    /// How many repositories are in, of how many.
    pub done: usize,
    pub total: usize,
    /// A clone failed: Open shows why.
    pub failed: bool,
}

impl SettingUp {
    /// The row's line under its name.
    pub(super) fn line(&self) -> String {
        if self.failed {
            return "The set-up stopped. Open it to see why.".into();
        }
        let noun = if self.total == 1 { "repository" } else { "repositories" };
        format!("{} of {} {noun} in, then its setup runs.", self.done, self.total)
    }

    /// How far it has come, 0 to 1.
    pub(super) fn fraction(&self) -> f32 {
        if self.total == 0 {
            return 0.;
        }
        self.done as f32 / self.total as f32
    }
}

/// The line under New sessions run when the cloud can't be picked: only while Nexus can't be reached. Setup never
/// blocks the cloud.
pub(super) fn cloud_blocked(offline: bool) -> Option<&'static str> {
    match default_for(offline, false, false) {
        RunDefault::Here(Why::Offline) => Some("Nexus can't be reached, so new sessions run here."),
        RunDefault::Cloud | RunDefault::Here(Why::Kept | Why::CloudOff) => None,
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

/// Gateway project `id`'s set-up dialog, while minimized and not yet ready.
fn setting_up(workspace: &Workspace, id: &str, cx: &App) -> Option<SettingUp> {
    let here = workspace.groups.clone_here.as_ref()?;
    let dialog = here.dialog.read(cx);
    if dialog.project_id != id || dialog.minimized.is_none() || here.ready {
        return None;
    }
    let (now, done, total) = dialog.progress();
    Some(SettingUp {
        now: now.to_string(),
        done,
        total,
        failed: dialog.phase() == super::project_clone_here::Phase::Failed,
    })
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
            trust_reading: locals.iter().any(|id| trust.menu_reading.contains_key(id)),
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
                if here.folder.is_none() {
                    here.clone_to = project.and_then(|project| default_project_folder(&mode.name_of(project)));
                    here.setting_up = setting_up(workspace, id, cx);
                }
                let blocked = cloud_blocked(mode.offline());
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
            None => super::project_clone_here::CloneHere::open(workspace, &project, name, false, window, cx),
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

    /// Open, on the minimized set-up's row: the dialog comes back, as from its sidebar chip.
    pub(super) fn open_set_up(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        super::project_clone_here::CloneHere::chip_clicked(workspace, window, cx);
    }

    /// Cancel, on the minimized set-up's row: the same as the dialog's. Nothing more is cloned, a running setup
    /// finishes in its folder, and the two choices come back. No confirm: Set up starts it again.
    pub(super) fn cancel_set_up(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
        if let Some(here) = workspace.groups.clone_here.as_ref() {
            here.dialog.clone().update(cx, |dialog, cx| dialog.cancel(cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{cloud_blocked, repos_in};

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
    fn the_cloud_waits_only_for_the_gateway() {
        assert_eq!(cloud_blocked(false), None, "setup never blocks the cloud");
        assert!(cloud_blocked(true).unwrap().contains("can't be reached"));
    }
}
