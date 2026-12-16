//! A project's repositories, changed from Project settings › General (design `pag_8x0WthVvlrT8`, board S2): Add
//! repository puts one of the organization's linked repositories in the project (`PUT /v1/projects/{id}/repos/{key}`),
//! Remove takes one out (`DELETE` on the same path). Each answers the project after, which replaces the listed one's
//! repositories. As the page's other writes: one at a time, nothing shows before the answer, a 403 demotes.

use gpui_kit::Context;
use serde_json::Value;

use super::project_create::{LinkedRepo, new_key};
use super::project_part_writes::refusal;
use super::project_store::{ProjectSummary, RepoRef, parse_project};
use super::projects_mode::ProjectsMode;
use nexus_desktop_services::gateway_call::Verb;

/// The repository change on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepoChange {
    Adding(String),
    Removing(String),
}

impl RepoChange {
    /// The repository's `owner/name`.
    pub fn name(&self) -> &str {
        match self {
            RepoChange::Adding(name) | RepoChange::Removing(name) => name,
        }
    }
}

/// The linked repositories the project does not have yet, for Add repository's list.
pub fn addable<'a>(linked: &'a [LinkedRepo], project: &ProjectSummary) -> Vec<&'a LinkedRepo> {
    linked
        .iter()
        .filter(|repo| {
            !project.repos.iter().any(|has| {
                has.repo_key.as_deref() == Some(repo.key.as_str())
                    || has.full_name.eq_ignore_ascii_case(&repo.full_name)
            })
        })
        .collect()
}

/// Why a change did not save, and whether it was a 403.
fn change_error(error: &nexus_client::Error, change: &RepoChange, project: &str) -> (String, bool) {
    let (line, refused) = refusal(error, project);
    let what = match change {
        RepoChange::Adding(name) => format!("{name} wasn't added."),
        RepoChange::Removing(name) => format!("{name} wasn't removed."),
    };
    (format!("{what} {line}"), refused)
}

impl ProjectsMode {
    /// Read the organization's linked repositories for Add repository, once per account.
    pub fn read_linked(&mut self, cx: &mut Context<Self>) {
        let gateway = self.gateway.clone();
        self.read_linked_for_offer(gateway, cx);
    }

    /// The repository change on its way in project `id`.
    pub fn repo_change(&self, id: &str) -> Option<&RepoChange> {
        self.page(id).and_then(|page| page.writes.repo_change.as_ref())
    }

    /// Why the last repository change in project `id` did not save.
    pub fn repo_line(&self, id: &str) -> Option<&str> {
        self.page(id).and_then(|page| page.writes.repos_line.as_deref())
    }

    /// Put linked repository `repo` in project `id` (`project`, its name, for the lines).
    pub fn add_repo(&mut self, id: &str, project: &str, repo: &LinkedRepo, cx: &mut Context<Self>) {
        let path = nexus_client::projects::repo(id, &repo.key);
        self.change_repo(
            id,
            project,
            Verb::Put,
            path,
            RepoChange::Adding(repo.full_name.clone()),
            cx,
        );
    }

    /// Take `repo` out of project `id`.
    pub fn remove_repo(&mut self, id: &str, project: &str, repo: &RepoRef, cx: &mut Context<Self>) {
        let Some(key) = repo.repo_key.as_deref() else {
            return;
        };
        let path = nexus_client::projects::repo(id, key);
        self.change_repo(
            id,
            project,
            Verb::Delete,
            path,
            RepoChange::Removing(repo.full_name.clone()),
            cx,
        );
    }

    fn change_repo(
        &mut self,
        id: &str,
        project: &str,
        verb: Verb,
        path: String,
        change: RepoChange,
        cx: &mut Context<Self>,
    ) {
        if self.page_mut(id).writes.repo_change.is_some() {
            return;
        }
        let (project_id, project, sent) = (id.to_string(), project.to_string(), change.clone());
        // Both routes take only the path; the PUT starts a check of the changed set on the Gateway.
        let task = self.send(verb, path, None, new_key(), cx, move |this, answer, _| {
            let writes = &mut this.page_mut(&project_id).writes;
            writes.repo_task = None;
            writes.repo_change = None;
            match answer {
                Ok(value) => {
                    writes.repos_line = None;
                    this.take_repos(&project_id, &value, &sent);
                }
                Err(error) => {
                    let (line, refused) = change_error(&error, &sent, &project);
                    writes.demoted |= refused;
                    writes.repos_line = Some(line);
                }
            }
        });
        if let Some(task) = task {
            let writes = &mut self.page_mut(id).writes;
            writes.repos_line = None;
            writes.repo_change = Some(change);
            writes.repo_task = Some(task);
            cx.notify();
        }
    }

    /// The project's answer after a change: its repositories replace the listed ones. An answer that doesn't parse
    /// still says the change was made: the listed repositories change by that one.
    fn take_repos(&mut self, id: &str, value: &Value, change: &RepoChange) {
        let Some(project) = self.store.listed_project_mut(id) else {
            return;
        };
        match parse_project(value) {
            Ok(after) if after.id == project.id => project.repos = after.repos,
            _ => {
                if let RepoChange::Removing(name) = change {
                    project.repos.retain(|repo| &repo.full_name != name);
                }
            }
        }
    }

    /// Dismiss the line of a change that did not save.
    pub fn clear_repo_line(&mut self, id: &str) {
        self.page_mut(id).writes.repos_line = None;
    }
}

#[cfg(test)]
#[path = "project_repo_edit_tests.rs"]
mod tests;
