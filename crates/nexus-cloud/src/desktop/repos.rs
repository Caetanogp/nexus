//! GitHub repository discovery for the cloud picker and New project.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::time::Duration;

use super::gateway::no_github_connection;
use super::{
    Cloud, CloudError, CloudRepo, GH_REPOS, GITHUB_NOT_CONNECTED, Owner, github_api, github_repo, parse_repos,
    ssh_error,
};

const PAGES: usize = 2;

/// A partial list cannot establish that the person lacks access to an absent repository.
#[derive(Debug, PartialEq)]
pub struct RepositoryList {
    pub repos: Vec<CloudRepo>,
    pub complete: bool,
}

impl RepositoryList {
    fn new(mut repos: Vec<CloudRepo>, complete: bool) -> Self {
        // A push between pages can move a repository. Keep its newest row, including the current spelling.
        repos.sort_by_key(|repo| Reverse(repo.pushed_at));
        let mut seen = HashSet::new();
        repos.retain(|repo| seen.insert(repo.name.to_ascii_lowercase()));
        Self { repos, complete }
    }
}

impl Cloud {
    /// List the person's repositories, newest push first. Gateway keeps the connector credential.
    pub async fn repos(&self, id: Option<&str>) -> Result<Vec<CloudRepo>, String> {
        Ok(self.repository_list(id).await?.repos)
    }

    /// Use the saved token or a machine login only when the route or the personal connection is missing.
    pub async fn repository_list(&self, id: Option<&str>) -> Result<RepositoryList, String> {
        let owner = self.inner.owner()?;
        if let Some(list) = self.connector_repos(owner).await? {
            return Ok(list);
        }
        if let Some(token) = self.inner.secrets(owner)?.github {
            let mut repos = Vec::new();
            let mut valid = true;
            for page in 1..=PAGES {
                self.inner.still(owner)?;
                let path = format!(
                    "/user/repos?affiliation=owner,collaborator,organization_member&sort=pushed&per_page=100&page={page}"
                );
                let answer = github_api(&self.inner.options.github_api, token.trim(), &path).await;
                self.inner.still(owner)?;
                let answer = answer?;
                let items = answer.as_array().ok_or("GitHub did not return a repository list.")?;
                let before = repos.len();
                repos.extend(items.iter().filter_map(github_repo));
                valid &= repos.len() - before == items.len();
                if items.len() < 100 {
                    return Ok(RepositoryList::new(repos, valid));
                }
            }
            return Ok(RepositoryList::new(repos, false));
        }
        let Some(id) = id else {
            return Err(GITHUB_NOT_CONNECTED.into());
        };
        let target = self.awake_as(owner, id).await?;
        self.inner.still(owner)?;
        let output = target.run(GH_REPOS, &[], None, Duration::from_secs(60)).await?;
        self.inner.still(owner)?;
        if !output.ok {
            return Err(ssh_error(&output.stderr)
                .map(|e| format!("Could not list your GitHub repositories: {e}"))
                .unwrap_or_else(|| {
                    "Could not list your GitHub repositories. Is GitHub connected on the machine?".into()
                }));
        }
        let repos = parse_repos(&output.stdout);
        let lines = output.stdout.lines().count();
        let complete = lines < 100 * PAGES && lines == repos.len();
        Ok(RepositoryList { repos, complete })
    }

    async fn connector_repos(&self, owner: Owner) -> Result<Option<RepositoryList>, String> {
        let owned = self.inner.provider(owner)?;
        let mut repos = Vec::new();
        let mut cursor: Option<String> = None;
        let mut filtered = false;
        for _ in 0..PAGES {
            let answer = owned.gateway()?.own_repos(cursor.as_deref()).await;
            self.inner.still(owner)?;
            match answer {
                Ok(page) => {
                    filtered |= page.filtered;
                    repos.extend(page.repos);
                    cursor = page.next;
                    if cursor.is_none() {
                        break;
                    }
                }
                // Discard any earlier pages. Never combine results from two different GitHub accounts.
                Err(error) if no_github_connection(&error) => return Ok(None),
                Err(error) => {
                    if matches!(
                        &error,
                        CloudError::Unauthorized(_) | CloudError::Api { status: 401, .. }
                    ) {
                        self.inner.refused(owner, &error);
                    }
                    return Err(error.to_string());
                }
            }
        }
        Ok(Some(RepositoryList::new(repos, cursor.is_none() && !filtered)))
    }
}
