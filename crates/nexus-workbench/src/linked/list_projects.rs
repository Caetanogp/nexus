//! Project discovery for subsessions, using the same lookup and checks as a start.

use serde_json::{Value, json};

use super::OrchError;
use super::caller_trust::{CallerTrust, REVIEW_PROJECT};
use super::cross_project::{OFF, project_verdict};
use crate::Workbench;
use crate::event::Project;
use crate::project_lookup::{github_repo, start_with};

impl Workbench {
    /// Lists the caller's visible projects and their start verdicts so the caller can name a target.
    pub async fn list_projects(&self, caller: &str, query: Option<&str>, limit: usize) -> Result<Value, OrchError> {
        let workbench = self.clone();
        let caller = caller.to_owned();
        let query = query.map(|query| query.trim().to_lowercase());
        // Reading the project list also reads git metadata for each folder.
        tokio::task::spawn_blocking(move || {
            let caller = workbench.orchestrating_parent(&caller)?;
            let ancestors = workbench.ancestors(&caller)?;
            let own = caller.summary.project_id.as_str();
            let root = ancestors.last().map_or(own, |root| root.summary.project_id.as_str());
            let cross_project = workbench.config().cross_project_on;
            let trust = workbench.caller_trusted(&caller);
            let review = matches!(trust, Ok(CallerTrust::ReviewContained { .. }));
            let all = workbench.store().projects()?;
            // A review session sees only its own project, whatever the cross-project setting.
            let visible = cross_project && !review;
            let mut matches = matching_projects(&all, own, visible, query.as_deref());
            let total = matches.len();
            matches.truncate(limit);
            let mut projects = Vec::with_capacity(matches.len());
            for project in matches {
                let trusted = match workbench.store().claude_trust(&project.id) {
                    // Preserve the caller's refusal when its own trust answer could not be read.
                    Err(_) if project.id == own && trust.is_err() => false,
                    answer => answer? == Some(true),
                };
                let refusal = trust
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|trust| trust.check_project(&project.id))
                    .and_then(|()| project_verdict(own, project, root, cross_project, trusted))
                    .err();
                let github = project.remotes.iter().find_map(|remote| github_repo(remote));
                let mut listed = json!({
                    "id": project.id,
                    "name": project.name,
                    "folder": project.path,
                    "github": github,
                    "trusted": trusted,
                    "this_session": project.id == own,
                    "start_with": start_with(&all, project, github.as_deref()),
                    "can_start": refusal.is_none(),
                    "refusal": refusal,
                });
                // A folder of repositories: start_session's `repo` names one of them.
                let folder = std::path::Path::new(&project.path);
                if !crate::git::in_repo(folder) {
                    listed["repos"] = json!(crate::repo_names(folder));
                }
                projects.push(listed);
            }
            Ok(json!({
                "cross_project": visible,
                "message": if review { Some(REVIEW_PROJECT) } else { (!cross_project).then_some(OFF) },
                "projects": projects,
                "total": total,
                "truncated": total > limit,
            }))
        })
        .await
        .map_err(|error| OrchError::from(error.to_string()))?
    }
}

/// Filters before sorting so the caller's project and pinned projects lead only when they match.
fn matching_projects<'a>(all: &'a [Project], own: &str, cross_project: bool, query: Option<&str>) -> Vec<&'a Project> {
    let mut matches: Vec<_> = all
        .iter()
        .filter(|project| !project.archived && (cross_project || project.id == own))
        .filter(|project| {
            query.is_none_or(|query| {
                project.name.to_lowercase().contains(query)
                    || project.path.to_lowercase().contains(query)
                    || project
                        .remotes
                        .iter()
                        .filter_map(|remote| github_repo(remote))
                        .any(|repo| repo.contains(query))
            })
        })
        .collect();
    matches.sort_by_cached_key(|project| {
        (
            project.id != own,
            !project.pinned,
            project.name.to_lowercase(),
            project.path.to_lowercase(),
        )
    });
    matches
}

#[cfg(test)]
#[path = "list_projects_tests.rs"]
mod tests;
