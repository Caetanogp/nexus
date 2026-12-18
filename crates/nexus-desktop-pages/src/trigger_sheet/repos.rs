//! What a GitHub trigger's Repositories select offers: "Every repository it works in", then each repository of the
//! projects the bot works in, with its project's name.

use crate::bot_new::ProjectChoice;

/// One repository the select lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoChoice {
    /// `owner/name`.
    pub repo: String,
    /// The name of the first project listed that has it.
    pub project: String,
}

/// The Repositories select's rows, and what "Every repository it works in" saves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepoOffer {
    /// The repositories of the projects the bot works in, each once: what "Every repository it works in" saves.
    pub every: Vec<String>,
    /// The repositories listed under it, each once.
    pub repos: Vec<RepoChoice>,
}

impl RepoOffer {
    /// The offer for a bot that works in `picked` (project ids) of `projects`. With no project picked, New bot lists
    /// the repositories of every project (`unpicked_lists_all`), since the person may pick projects later; a saved bot
    /// lists none.
    pub fn new(projects: &[ProjectChoice], picked: &[String], unpicked_lists_all: bool) -> Self {
        let works_in: Vec<&ProjectChoice> = projects.iter().filter(|project| picked.contains(&project.id)).collect();
        let mut every: Vec<String> = Vec::new();
        for repo in works_in.iter().flat_map(|project| &project.repos) {
            if !every.contains(repo) {
                every.push(repo.clone());
            }
        }
        let listed = if works_in.is_empty() && unpicked_lists_all {
            projects.iter().collect()
        } else {
            works_in
        };
        let mut repos: Vec<RepoChoice> = Vec::new();
        for project in listed {
            for repo in &project.repos {
                if !repos.iter().any(|listed| listed.repo == *repo) {
                    repos.push(RepoChoice {
                        repo: repo.clone(),
                        project: project.name.clone(),
                    });
                }
            }
        }
        Self { every, repos }
    }
}

#[cfg(test)]
#[path = "repos_tests.rs"]
mod tests;
