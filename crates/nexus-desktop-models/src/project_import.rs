//! Import local projects into the organization's Gateway projects, with no UI: what happens to each local project. A
//! folder the person put in a project already shows as joined; one whose repository is in one or several projects
//! links to the one picked (a remote alone never joins it: `project_store::folder_owner`); one whose repository the
//! organization linked, and no project lists, becomes a new project with it; the rest stay on this computer. Nothing local is deleted. The sheet that runs it is
//! `workspace/project_import_run.rs`.

use crate::code_sessions::CodeProject;
use crate::plain_project::PlainProject;
use crate::project_create::{LinkedRepo, linked_for};
use crate::project_store::{ProjectSummary, remotes_key};

/// What importing one local project does.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Its repository is in one project or several: it joins the one picked. A repository in one project is picked
    /// already. One in `several`, counting those hidden here, has nothing picked until the person picks, even when
    /// only one shows as a choice.
    Link {
        choices: Vec<(String, String)>,
        several: bool,
    },
    /// No project lists its repository, which the organization linked: a new project with it.
    New { repo: LinkedRepo },
    /// It stays on this computer, and why.
    Stay(String),
}

impl Outcome {
    pub fn moves(&self) -> bool {
        !matches!(self, Outcome::Stay(_))
    }

    /// The project a Link joins before the person picks: its only choice. A repository in several projects has
    /// none, so no folder joins a project nobody chose.
    pub fn default_pick(&self) -> Option<&str> {
        match self {
            Outcome::Link {
                choices,
                several: false,
            } => choices.first().map(|(id, _)| id.as_str()),
            _ => None,
        }
    }
}

/// One local project in the sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The local project's id (a Code project's, or a plain project's).
    pub local: String,
    pub name: String,
    /// "~/code/web · acme/web", or "Chats only, no folder".
    pub detail: String,
    pub outcome: Outcome,
}

/// A local project already in a Gateway project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joined {
    pub name: String,
    /// The project lists the folder's repository. Otherwise the person linked a folder whose remote it does not list.
    pub by_remote: bool,
}

/// The sheet: a row per local project that is not in a Gateway project yet, and those that are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub rows: Vec<Row>,
    pub joined: Vec<Joined>,
}

impl Plan {
    /// How many rows can move.
    pub fn movable(&self) -> usize {
        self.rows.iter().filter(|row| row.outcome.moves()).count()
    }

    /// The sheet's one line for the folders already in a project, saying only what is so: whether each one's project
    /// lists its repository. None for no folder.
    pub fn joined_text(&self) -> Option<String> {
        let names = |by_remote: bool| -> Vec<&str> {
            self.joined
                .iter()
                .filter(|joined| joined.by_remote == by_remote)
                .map(|joined| joined.name.as_str())
                .collect()
        };
        let listed = match names(true).as_slice() {
            [] => None,
            [one] => Some(format!("{one} already joined its project, which lists its repo.")),
            many => Some(format!(
                "{} already joined their projects, which list their repos.",
                many.join(" and ")
            )),
        };
        let unlisted = match names(false).as_slice() {
            [] => None,
            [one] => Some(format!("{one} already joined a project that doesn't list its repo.")),
            many => Some(format!(
                "{} already joined projects that don't list their repos.",
                many.join(" and ")
            )),
        };
        match (listed, unlisted) {
            (Some(listed), Some(unlisted)) => Some(format!("{listed} {unlisted}")),
            (one, other) => one.or(other),
        }
    }
}

/// The sheet for this computer's `folders` (each with its path, if read) and `plain` projects. `placed` gives the
/// Gateway project whose group a folder already shows in; `hidden` says whether a project is hidden here.
pub fn plan(
    folders: &[(&CodeProject, Option<String>)],
    plain: &[PlainProject],
    projects: &[ProjectSummary],
    linked: &[LinkedRepo],
    placed: &dyn Fn(&CodeProject) -> Option<String>,
    hidden: &dyn Fn(&str) -> bool,
    org: &str,
) -> Plan {
    let mut plan = Plan::default();
    for (folder, path) in folders.iter().filter(|(folder, _)| folder.machine.is_none()) {
        let key = remotes_key(&folder.remotes);
        if let Some(owner) = placed(folder) {
            let by_remote = key.as_ref().is_some_and(|key| {
                projects
                    .iter()
                    .any(|project| project.id == owner && project.repos.iter().any(|repo| &repo.key == key))
            });
            plan.joined.push(Joined {
                name: folder.name.clone(),
                by_remote,
            });
            continue;
        }
        let full_name = key
            .as_deref()
            .map(|key| key.split_once('/').map_or(key, |(_, name)| name).to_string());
        let detail = [path.clone(), full_name.clone()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        let outcome = match (&key, &full_name) {
            (Some(key), Some(full_name)) => {
                let owners: Vec<&ProjectSummary> = projects
                    .iter()
                    .filter(|project| project.repos.iter().any(|repo| &repo.key == key))
                    .collect();
                match owners.as_slice() {
                    [] => match linked_for(linked, key) {
                        Some(repo) => Outcome::New { repo: repo.clone() },
                        None => Outcome::Stay(format!("{full_name} isn't linked to {org}")),
                    },
                    [one] if hidden(&one.id) => {
                        Outcome::Stay(format!("its project, {}, is hidden on this computer", one.name))
                    }
                    owners => Outcome::Link {
                        choices: owners
                            .iter()
                            .filter(|owner| !hidden(&owner.id))
                            .map(|owner| (owner.id.clone(), owner.name.clone()))
                            .collect(),
                        several: owners.len() > 1,
                    },
                }
            }
            _ => Outcome::Stay("it has no git remote".into()),
        };
        // A repository in several projects, all hidden here: nothing to pick.
        let outcome = match outcome {
            Outcome::Link { choices, .. } if choices.is_empty() => {
                Outcome::Stay("its projects are hidden on this computer".into())
            }
            outcome => outcome,
        };
        plan.rows.push(Row {
            local: folder.id.clone(),
            name: folder.name.clone(),
            detail,
            outcome,
        });
    }
    for project in plain {
        plan.rows.push(Row {
            local: project.id.clone(),
            name: project.name.clone(),
            detail: "Chats only, no folder".into(),
            outcome: Outcome::Stay("it has no repository".into()),
        });
    }
    // What moves first, in the order the person knows them; what stays after.
    plan.rows.sort_by_key(|row| !row.outcome.moves());
    plan
}

/// What a plan reads of this computer and of the Gateway list, taken at once: the sheet keeps it until the linked
/// repositories arrive.
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    /// This computer's folders, each with its path when it was read.
    pub folders: Vec<(CodeProject, Option<String>)>,
    pub plain: Vec<PlainProject>,
    pub projects: Vec<ProjectSummary>,
    /// The folders that already show in a Gateway project's group: local id to Gateway project id.
    pub placed: std::collections::HashMap<String, String>,
    /// The Gateway projects hidden on this computer, by id.
    pub hidden: std::collections::HashSet<String>,
    /// The organization's name as the person reads it.
    pub org: String,
}

impl Inputs {
    /// Local mode's inputs: there is no Gateway list, so no project holds a repository, no folder is in a group, and
    /// none is hidden. `path` reads each folder's path.
    pub fn local(
        projects: &[CodeProject],
        plain: &[PlainProject],
        org: String,
        path: &dyn Fn(&str) -> Option<String>,
    ) -> Self {
        Self {
            folders: projects
                .iter()
                .filter(|project| project.machine.is_none())
                .map(|project| (project.clone(), path(&project.id)))
                .collect(),
            plain: plain.to_vec(),
            org,
            ..Self::default()
        }
    }

    /// Whether a folder here with a git remote could join, in Local mode: with no Gateway list, every one could.
    pub fn local_unplaced(projects: &[CodeProject]) -> bool {
        projects
            .iter()
            .any(|project| project.machine.is_none() && !project.remotes.is_empty())
    }

    /// The sheet's plan with the organization's `linked` repositories.
    pub fn plan(&self, linked: &[LinkedRepo]) -> Plan {
        let folders: Vec<(&CodeProject, Option<String>)> = self
            .folders
            .iter()
            .map(|(folder, path)| (folder, path.clone()))
            .collect();
        plan(
            &folders,
            &self.plain,
            &self.projects,
            linked,
            &|folder| self.placed.get(&folder.id).cloned(),
            &|id| self.hidden.contains(id),
            &self.org,
        )
    }
}

#[cfg(test)]
#[path = "project_import_tests.rs"]
mod tests;
