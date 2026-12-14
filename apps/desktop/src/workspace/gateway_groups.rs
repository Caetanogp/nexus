//! Gateway projects as the sidebar's groups (Gateway mode only). Each Gateway project is one group; a folder on this
//! computer joins it only through its link (its set-up dialog, or Import), never by its remote alone, and a cloud
//! session joins by its repository (`project_store::folder_owner`). Folders in no Gateway project, and plain projects,
//! stay under "On this computer" as they are. A group is drawn by the same code as a repository's (`render_projects`), with a stand-in
//! lead, `gw:<id>`, for the Gateway project.
//!
//! Pin, order and fold are this computer's. A Gateway project that was never pinned or moved here takes its folders'
//! pin and their sessions' order, so nothing jumps when the organization turns projects on; Local mode keeps its own.
//!
//! [`GatewayGroups`] reads the projects model and this computer's groups; the window makes one with
//! `Workspace::gateway_view` (`org_scope.rs`).

use crate::code::{CodeProject, CodeSession};
use crate::models::gateway_project_delete::Left;
use crate::models::gateway_projects::Listed;
use crate::models::project_import::Inputs;
use crate::models::project_store::{ProjectSummary, folder_owner, owner_of};
use crate::models::projects_mode::ProjectsMode;
use crate::project_groups::Groups;

use super::cloud_default::{InProject, cloud_repo};
use super::repo_groups::RepoGroup;

/// The prefix of a Gateway project's group id and order key: `gw:<id>`, never a Code project's id.
pub(super) const GATEWAY_KEY: &str = "gw:";

/// The Gateway id a lead or an order key names, if it is a Gateway project's.
pub(super) fn gateway_id(key: &str) -> Option<&str> {
    key.strip_prefix(GATEWAY_KEY)
}

/// The Gateway projects (Gateway mode, with a list) with this computer's groups and Code projects.
pub(super) struct GatewayGroups<'a> {
    mode: &'a ProjectsMode,
    listed: &'a Listed,
    groups: &'a Groups,
    projects: &'a [CodeProject],
}

impl<'a> GatewayGroups<'a> {
    /// None in Local mode, or before any list (saved or read).
    pub(super) fn new(mode: &'a ProjectsMode, groups: &'a Groups, projects: &'a [CodeProject]) -> Option<Self> {
        Some(Self {
            listed: mode.gateway_projects()?,
            mode,
            groups,
            projects,
        })
    }

    /// The Gateway projects shown, in the Gateway's order: hidden ones are left out.
    pub(super) fn shown(&self) -> Vec<&'a ProjectSummary> {
        self.listed
            .projects
            .iter()
            .filter(|project| !self.groups.gateway_hidden(&project.id))
            .collect()
    }

    /// The Gateway projects hidden on this computer, for "Archived": each id with the name it shows.
    pub(super) fn hidden(&self) -> Vec<(String, String)> {
        self.listed
            .projects
            .iter()
            .filter(|project| self.groups.gateway_hidden(&project.id))
            .map(|project| (project.id.clone(), self.mode.name_of(project)))
            .collect()
    }

    /// The Gateway project a Code project's sessions show in: a folder here only by its link; a copy on another machine
    /// by its link, else its repository's one shown project. A hidden project's folders stay on this computer's list.
    pub(super) fn owner(&self, project: &CodeProject) -> Option<String> {
        // A folder the person put in a project (set-up dialog, Import) joins it, and so does a cloud machine Gateway
        // started from a project here (`cloud_default.rs`). Another copy on another machine goes by its repository.
        let groups = self.groups;
        let picks = |local: &str| match project.machine.as_deref() {
            None => groups.gateway_link(local).map(str::to_string),
            Some(machine) => groups.gateway_machine(machine).map(str::to_string),
        };
        folder_owner(&self.listed.projects, project, &picks)
            .map(|(owner, _)| owner)
            .filter(|owner| !self.groups.gateway_hidden(&owner.id))
            .map(|owner| owner.id.clone())
    }

    /// Whether `member` of Gateway project `id`'s group is the project's own copy: a folder the person put in it (its
    /// set-up dialog, or Import), or a machine started for it. A copy on another machine that joined only because it
    /// has one of the project's repositories is another clone: the group shows its sessions, but the "+" never starts
    /// there.
    pub(super) fn own_copy(&self, member: &CodeProject, id: &str) -> bool {
        match member.machine.as_deref() {
            None => self.groups.gateway_link(&member.id) == Some(id),
            Some(machine) => self.groups.gateway_machine(machine) == Some(id),
        }
    }

    /// The Gateway project of this computer's project `local`, or Gateway project `gateway`, for New session's cloud
    /// default (`cloud_default.rs`). None when it is not a shown Gateway project.
    pub(super) fn in_project(&self, local: Option<&str>, gateway: Option<&str>) -> Option<InProject> {
        let id = match gateway {
            Some(id) => id.to_string(),
            None => {
                let project = self
                    .projects
                    .iter()
                    .find(|project| Some(project.id.as_str()) == local)?;
                self.owner(project)?
            }
        };
        let summary = self.shown().into_iter().find(|project| project.id == id)?;
        Some(InProject {
            name: self.mode.name_of(summary),
            repo: summary.repos.first().and_then(|repo| cloud_repo(&repo.key)),
            keys: summary.repos.iter().map(|repo| repo.key.to_lowercase()).collect(),
            id,
        })
    }

    /// For a session in a Gateway group: whether it runs on this computer. None outside a Gateway group, where the
    /// session row stays as in Local mode.
    pub(super) fn session_here(&self, session: &str) -> Option<bool> {
        let (project, own) = self.projects.iter().find_map(|project| {
            let own = project.sessions.iter().find(|own| own.id == session)?;
            Some((project, own))
        })?;
        self.owner(project)?;
        Some(project.machine.is_none() && own.machine.is_none())
    }

    /// Whether a shown Gateway project, the only one to list it, has repository `key` (`host/owner/name`).
    pub(super) fn lists(&self, key: &str) -> bool {
        owner_of(&self.listed.projects, key).is_some_and(|owner| !self.groups.gateway_hidden(&owner.id))
    }

    /// One stand-in lead per shown Gateway project: its id is `gw:<id>`, its name the one shown (a rename being
    /// saved shows at once), its remotes its repositories, and its pin this computer's.
    pub(super) fn leads(&self) -> Vec<CodeProject> {
        self.shown()
            .into_iter()
            .map(|project| CodeProject {
                id: format!("{GATEWAY_KEY}{}", project.id),
                name: self.mode.name_of(project),
                branch: None,
                pinned: self.pinned(&project.id),
                remotes: project
                    .repos
                    .iter()
                    .map(|repo| format!("https://{}", repo.key))
                    .collect(),
                sessions: Vec::new(),
                machine: None,
                added_at: 0,
                empty_workspace: false,
            })
            .collect()
    }

    /// Whether Gateway project `id` is pinned here: as the person set it, else as one of its folders here is.
    pub(super) fn pinned(&self, id: &str) -> bool {
        self.groups.gateway_pin(id).unwrap_or_else(|| {
            self.projects.iter().any(|project| {
                project.machine.is_none() && project.pinned && self.owner(project).as_deref() == Some(id)
            })
        })
    }

    /// `listed` split in two: the Gateway projects' groups, one per lead in `leads`' order, and what is left for "On this
    /// computer". A group's sessions keep `code::place_order` across its folders and machines.
    pub(super) fn groups<'b>(
        &self,
        leads: &'b [CodeProject],
        listed: Vec<(&'b CodeProject, Vec<&'b CodeSession>)>,
    ) -> (
        Vec<RepoGroup<'b, &'b CodeSession>>,
        Vec<(&'b CodeProject, Vec<&'b CodeSession>)>,
    ) {
        let mut groups: Vec<RepoGroup<'b, &'b CodeSession>> = leads
            .iter()
            .map(|lead| RepoGroup {
                lead,
                members: Vec::new(),
                sessions: Vec::new(),
                gateway: true,
            })
            .collect();
        let mut rest = Vec::new();
        for (project, sessions) in listed {
            let at = self.owner(project).and_then(|owner| {
                groups
                    .iter()
                    .position(|group| gateway_id(&group.lead.id) == Some(owner.as_str()))
            });
            match at {
                Some(at) => {
                    let group = &mut groups[at];
                    // This computer's folders first: the "+" opens on the first copy that answers.
                    if project.machine.is_none() {
                        let local = group
                            .members
                            .iter()
                            .take_while(|member| member.machine.is_none())
                            .count();
                        group.members.insert(local, project);
                    } else {
                        group.members.push(project);
                    }
                    group.sessions.extend(sessions);
                }
                None => rest.push((project, sessions)),
            }
        }
        for group in &mut groups {
            group.sessions.sort_by(|a, b| crate::code::place_order(a, b));
        }
        (groups, rest)
    }

    /// The order of a Gateway group's sessions: the person's, else the one they gave the folder used last.
    pub(super) fn session_order(&self, group: &RepoGroup<'_, &CodeSession>) -> Vec<String> {
        let own = self.groups.session_order(&group.lead.id);
        if !own.is_empty() {
            return own.to_vec();
        }
        group
            .members
            .iter()
            .filter(|member| !self.groups.session_order(&member.id).is_empty())
            .max_by_key(|member| {
                group
                    .sessions
                    .iter()
                    .filter(|session| member.sessions.iter().any(|own| own.id == session.id))
                    .map(|session| session.acted_at)
                    .max()
                    .unwrap_or(0)
            })
            .map(|member| self.groups.session_order(&member.id).to_vec())
            .unwrap_or_default()
    }

    /// The Gateway projects' order: the person's, else Local mode's order with each linked repository's place taken
    /// by its Gateway project.
    pub(super) fn project_order(&self) -> Vec<String> {
        let own = self.groups.gateway_order();
        if !own.is_empty() {
            return own.to_vec();
        }
        let mut order: Vec<String> = Vec::new();
        for key in self.groups.project_order() {
            let Some(repo) = key.strip_prefix("repo:") else {
                continue;
            };
            if let Some(owner) = owner_of(&self.listed.projects, repo) {
                let key = format!("{GATEWAY_KEY}{}", owner.id);
                if !order.contains(&key) {
                    order.push(key);
                }
            }
        }
        order
    }

    /// Whether a folder here with a git remote is in no Gateway group yet: only then can Import offer something.
    pub(super) fn unplaced(&self) -> bool {
        self.projects
            .iter()
            .any(|project| project.machine.is_none() && !project.remotes.is_empty() && self.owner(project).is_none())
    }

    /// What Import's plan reads (`project_import::Inputs`): this computer's folders, each with the path `path` reads,
    /// its plain projects, the Gateway list, which folders are placed, and which projects are hidden here.
    pub(super) fn import_inputs(&self, org: String, path: &dyn Fn(&str) -> Option<String>) -> Inputs {
        let here = self.projects.iter().filter(|project| project.machine.is_none());
        Inputs {
            folders: here
                .clone()
                .map(|project| (project.clone(), path(&project.id)))
                .collect(),
            plain: self.groups.projects.clone(),
            projects: self.listed.projects.clone(),
            placed: here
                .filter(|project| self.owner(project).is_some())
                .map(|project| project.id.clone())
                .collect(),
            hidden: self
                .listed
                .projects
                .iter()
                .filter(|project| self.groups.gateway_hidden(&project.id))
                .map(|project| project.id.clone())
                .collect(),
            org,
        }
    }

    /// The project that left the list (deleted, or the person left it) that folder `project` here was in, now that no
    /// listed project holds it: its "On this computer" row says so (`gateway_project_delete.rs`).
    pub(super) fn left_owner(&self, project: &CodeProject) -> Option<&'a Left> {
        let left = self.mode.left_projects();
        if left.is_empty() || project.machine.is_some() {
            return None;
        }
        let picks = |local: &str| self.groups.gateway_link(local).map(str::to_string);
        if folder_owner(&self.listed.projects, project, &picks).is_some() {
            return None;
        }
        let gone: Vec<ProjectSummary> = left.iter().map(|left| left.project.clone()).collect();
        let (owner, _) = folder_owner(&gone, project, &picks)?;
        left.iter().find(|left| left.project.id == owner.id)
    }

    /// The projects that left the list while this window watched.
    pub(super) fn left_projects(&self) -> &'a [Left] {
        self.mode.left_projects()
    }

    /// This computer's sessions in Gateway project `id`'s folders, listed or left.
    pub(super) fn sessions_here(&self, id: &str) -> usize {
        self.projects
            .iter()
            .filter(|project| project.machine.is_none())
            .filter(|project| {
                self.owner(project).as_deref() == Some(id)
                    || self.left_owner(project).is_some_and(|left| left.project.id == id)
            })
            .map(|project| project.sessions.len())
            .sum()
    }

    /// Whether a folder here was in Gateway project `id`, listed or left.
    pub(super) fn has_folder_here(&self, id: &str) -> bool {
        self.projects
            .iter()
            .filter(|project| project.machine.is_none())
            .any(|project| {
                self.owner(project).as_deref() == Some(id)
                    || self.left_owner(project).is_some_and(|left| left.project.id == id)
            })
    }
}
