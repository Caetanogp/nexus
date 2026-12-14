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
    /// Its repository is in several projects: it joins the one picked (the first, until the person picks).
    Link { choices: Vec<(String, String)> },
    /// No project lists its repository, which the organization linked: a new project with it.
    New { repo: LinkedRepo },
    /// It stays on this computer, and why.
    Stay(String),
}

impl Outcome {
    pub fn moves(&self) -> bool {
        !matches!(self, Outcome::Stay(_))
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

/// The sheet: a row per local project that is not in a Gateway project yet, and the names of those that are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub rows: Vec<Row>,
    pub joined: Vec<String>,
}

impl Plan {
    /// How many rows can move.
    pub fn movable(&self) -> usize {
        self.rows.iter().filter(|row| row.outcome.moves()).count()
    }
}

/// The sheet for this computer's `folders` (each with its path, if read) and `plain` projects. `placed` says whether a
/// folder already shows in a Gateway project's group; `hidden` whether a project is hidden here.
pub fn plan(
    folders: &[(&CodeProject, Option<String>)],
    plain: &[PlainProject],
    projects: &[ProjectSummary],
    linked: &[LinkedRepo],
    placed: &dyn Fn(&CodeProject) -> bool,
    hidden: &dyn Fn(&str) -> bool,
    org: &str,
) -> Plan {
    let mut plan = Plan::default();
    for (folder, path) in folders.iter().filter(|(folder, _)| folder.machine.is_none()) {
        if placed(folder) {
            plan.joined.push(folder.name.clone());
            continue;
        }
        let key = remotes_key(&folder.remotes);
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
                    },
                }
            }
            _ => Outcome::Stay("it has no git remote".into()),
        };
        // A repository in several projects, all hidden here: nothing to pick.
        let outcome = match outcome {
            Outcome::Link { choices } if choices.is_empty() => {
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
    /// The folders that already show in a Gateway project's group, by id.
    pub placed: std::collections::HashSet<String>,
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
            &|folder| self.placed.contains(&folder.id),
            &|id| self.hidden.contains(id),
            &self.org,
        )
    }
}

#[cfg(test)]
#[path = "project_import_tests.rs"]
mod tests;
