//! Cloud by default (M7). In Gateway mode, a new session in a Gateway project whose setup is checked (Cloud ready)
//! runs in the cloud with no choice made: Gateway starts it with every repository of the project and its setup
//! (`cloud/project_start.rs`). Anything else runs on this computer, as before. The machine chip names the project's
//! default (board N-READY-B) and opens Runs on, where the person can pick another place. A pick is kept for the project
//! on this computer only when it differs from the default; picking the cloud again clears it.
//!
//! The setup status is the projects model's (`ProjectsMode::setup_of`), read again when New session opens in the
//! project. While the person has not picked, the default follows the status as it arrives, and the project's row in
//! Runs on says that new sessions run on this computer until its setup is checked, with the button to its Setup page.
//! Local mode has no Gateway projects, so nothing here runs there: no project start, no `/v1/projects` call, no write.
//!
//! The state is New session's cloud parts ([`CloudUi`]): the project it is in and whether the person picked. What the
//! default is comes from the projects model and this computer's groups; the window only carries the result out
//! (`cloud_view.rs`).

use gpui_kit::*;

use super::cloud_view::CloudUi;
use super::new_code::CodeForm;
use crate::cloud::{CloudRepo, CloudStart};
use crate::code::CodeProject;
use crate::models::project_store::SetupStatus;
use crate::models::projects_mode::ProjectsMode;
use crate::project_groups::Groups;

/// The Gateway project a new session is in.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct InProject {
    /// `prj_…`.
    pub id: String,
    pub name: String,
    /// Its first repository: the one a cloud start shows in the project chip.
    pub repo: Option<CloudRepo>,
    /// Every repository's key (`host/owner/name`, lowercase): a cloud pick of any of them starts from the project.
    pub keys: Vec<String>,
}

/// Where a new session in a Gateway project runs when the person has not picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RunDefault {
    Cloud,
    Here(Why),
}

/// Why it runs on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    /// The setup is not checked: needs setup, verifying, failed, or not read yet.
    NotReady,
    /// The Gateway could not be reached: nothing starts in the cloud, and nothing waits to.
    Offline,
    /// The person set this project's new sessions to run here.
    Kept,
}

/// The default, from what is known.
pub(super) fn default_for(offline: bool, status: Option<SetupStatus>, kept_here: bool) -> RunDefault {
    if kept_here {
        RunDefault::Here(Why::Kept)
    } else if offline {
        RunDefault::Here(Why::Offline)
    } else if status == Some(SetupStatus::Ok) {
        RunDefault::Cloud
    } else {
        RunDefault::Here(Why::NotReady)
    }
}

/// Where a new session in `project` runs when the person has not picked: its setup status as the projects model has
/// it (read again, else listed), and the pick this computer keeps for it.
pub(super) fn run_default(project: &InProject, mode: &ProjectsMode, groups: &Groups) -> RunDefault {
    let status = mode.setup_of(&project.id).and_then(|setup| setup.status).or_else(|| {
        mode.gateway_projects()
            .and_then(|listed| listed.projects.iter().find(|summary| summary.id == project.id))
            .and_then(|summary| summary.setup)
    });
    default_for(mode.offline(), status, groups.runs_here(&project.id))
}

/// The one line under the project's row in Runs on while its default is this computer.
pub(super) fn why_line(why: Why) -> &'static str {
    match why {
        Why::NotReady => "New sessions run on this computer until its setup is checked",
        Why::Offline => "Nexus can't be reached, so new sessions run here",
        Why::Kept => "You set new sessions here to run on this computer",
    }
}

/// The button beside [`why_line`]'s line: it opens the project's page on Setup, where the setup is checked. None for a
/// line with nothing to open: the page does not load offline, and a kept pick is the person's own.
pub(super) fn why_action(why: Why) -> Option<&'static str> {
    match why {
        Why::NotReady => Some("Open Setup"),
        Why::Offline | Why::Kept => None,
    }
}

/// The machine chip's word for the project's default (board N-READY-B).
pub(super) fn chip_label(project: &InProject) -> String {
    format!("{}'s default", project.name)
}

/// A Gateway repository key (`host/owner/name`) as the cloud's repository pick.
pub(super) fn cloud_repo(key: &str) -> Option<CloudRepo> {
    let repo = crate::links::repo_ref(&format!("https://{key}"))?;
    Some(CloudRepo {
        name: repo.path.clone(),
        url: format!("https://{}/{}", repo.host, repo.path),
        private: false,
        pushed_at: None,
    })
}

/// A project start made its session: its machine's sessions show in the project's group from now on. Whether the
/// groups changed, to save them.
pub(super) fn place_project_start(groups: &mut Groups, start: &CloudStart) -> bool {
    let run = &start.run;
    let Some(project) = run.project_id() else {
        return false;
    };
    run.machine()
        .is_some_and(|machine| groups.set_gateway_machine(&machine, project))
}

impl CloudUi {
    /// New session opened in Gateway project `project` (None: in none): the session runs where the project's default
    /// says until the person picks.
    pub(super) fn enter_project(&mut self, project: Option<InProject>) {
        self.run_picked = false;
        self.project = project;
    }

    /// Where the session goes to follow its project's default, while nobody picked: the project and whether it is the
    /// cloud. None when it is there already.
    pub(super) fn default_move(&self, mode: &ProjectsMode, groups: &Groups) -> Option<(InProject, bool)> {
        if self.run_picked {
            return None;
        }
        let project = self.project.clone()?;
        let cloud = run_default(&project, mode, groups) == RunDefault::Cloud && project.repo.is_some();
        (cloud != self.on).then_some((project, cloud))
    }

    /// The session goes to the cloud on its project's default: on `here`, the folder's own repository, when it is the
    /// project's; else on the project's first.
    pub(super) fn follow_to_cloud(&mut self, project: &InProject, here: Option<CloudRepo>) {
        let here =
            here.filter(|repo| super::repo_groups::cloud_repo_key(repo).is_some_and(|key| project.keys.contains(&key)));
        self.on = true;
        self.repo = here.or_else(|| project.repo.clone());
        self.missing = None;
    }

    /// Whether the new session starts from the project (`POST /v1/sessions`): Cloud is picked, in a Gateway project
    /// whose default is the cloud, on one of its repositories. Another repository picked from the menu starts from
    /// that repository alone, as before.
    pub(super) fn project_start(&self, mode: &ProjectsMode, groups: &Groups) -> Option<InProject> {
        let project = self.project.as_ref()?;
        let picked = self.repo.as_ref().and_then(super::repo_groups::cloud_repo_key);
        let in_project = picked.is_some_and(|key| project.keys.contains(&key));
        (self.on && in_project && run_default(project, mode, groups) == RunDefault::Cloud).then(|| project.clone())
    }

    /// The machine chip while the session follows the project's cloud default (board N-READY-B).
    pub(super) fn default_chip(&self, mode: &ProjectsMode, groups: &Groups) -> Option<SharedString> {
        self.project_start(mode, groups)
            .filter(|_| !self.run_picked)
            .map(|project| chip_label(&project).into())
    }

    /// The project's row in Runs on, as drawn: whether it is checked, and why it is greyed. None outside a Gateway
    /// project.
    pub(super) fn default_row(&self, mode: &ProjectsMode, groups: &Groups) -> Option<(bool, Option<Why>)> {
        let project = self.project.as_ref()?;
        let blocked = match run_default(project, mode, groups) {
            RunDefault::Here(why @ (Why::NotReady | Why::Offline)) => Some(why),
            _ => None,
        };
        Some((self.default_chip(mode, groups).is_some(), blocked))
    }

    /// The person picked where the new session runs in Runs on: in the cloud, or not. A pick away from a cloud default
    /// is kept for the project on this computer; the cloud clears it. Whether the groups changed, to save them.
    pub(super) fn pick_run(&mut self, cloud: bool, mode: &ProjectsMode, groups: &mut Groups) -> bool {
        self.run_picked = true;
        let Some(project) = &self.project else {
            return false;
        };
        if cloud {
            groups.set_runs_here(&project.id, false)
        } else {
            run_default(project, mode, groups) == RunDefault::Cloud && groups.set_runs_here(&project.id, true)
        }
    }

    /// "Cloud by default for this project" picked in Runs on: the kept pick goes, and the session follows the
    /// project's default again. None outside a Gateway project; else whether the groups changed, to save them.
    pub(super) fn follow_default_again(&mut self, groups: &mut Groups) -> Option<bool> {
        let project = self.project.as_ref()?;
        let changed = groups.set_runs_here(&project.id, false);
        self.run_picked = false;
        Some(changed)
    }

    /// Gateway refused a project start: the session runs on this computer, in the folder here that has the
    /// repository, else with the offer to clone it: the repository to offer comes back, for the window to open the
    /// missing-folder dialog. The refusal is not kept as the person's pick.
    pub(super) fn run_here_after_refusal(
        &mut self,
        form: &mut CodeForm,
        projects: &[CodeProject],
    ) -> Option<CloudRepo> {
        let repo = self.repo.clone().filter(|_| self.on);
        self.on = false;
        self.run_picked = true;
        let key = repo.as_ref().and_then(super::repo_groups::cloud_repo_key);
        let copy = projects
            .iter()
            .find(|project| {
                project.machine.is_none() && key.is_some() && super::repo_groups::repo_key(&project.remotes) == key
            })
            .map(|project| project.id.clone());
        match copy {
            Some(copy) => {
                form.project = Some(copy);
                form.plain = false;
                form.use_project();
            }
            None => {
                form.project = None;
                self.missing = None;
                return repo;
            }
        }
        None
    }
}

#[cfg(test)]
#[path = "cloud_default_tests.rs"]
mod tests;
