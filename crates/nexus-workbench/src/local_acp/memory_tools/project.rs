use std::path::{Path, PathBuf};

use nexus_agent_memory::{Repository, Sharing};

use crate::{Config, Result, Store, Workbench};

pub(in crate::local_acp) const OUTSIDE_PROJECT: &str =
    "Choose the registered project folder or one of its worktrees for local ACP memory.";

pub(super) struct MemoryProject {
    id: String,
    path: String,
    review: bool,
    pub(super) repository: Option<Repository>,
}

impl MemoryProject {
    pub(super) fn resolve(store: &Store, id: String, cwd: &Path, config: &Config) -> Result<Self> {
        let project = store.project(&id)?.ok_or(OUTSIDE_PROJECT)?;
        let root = canonical(&project.path)?;
        let cwd = canonical(cwd)?;
        if cwd != root
            && !Repository::worktrees(&root)
                .iter()
                .any(|worktree| worktree.canonicalize().as_ref().is_ok_and(|path| path == &cwd))
        {
            return Err(OUTSIDE_PROJECT.into());
        }
        // Review forks retain their review metadata even when their paths are outside the review directory.
        let in_reviews = config
            .reviews
            .as_ref()
            .and_then(|root| root.canonicalize().ok())
            .is_some_and(|root| cwd.starts_with(root));
        let review = in_reviews
            || store
                .threads(&config.scope)?
                .iter()
                .filter_map(|thread| thread.summary.worktree.as_ref())
                .any(|worktree| {
                    worktree.review.is_some()
                        && !worktree.removed
                        && Path::new(&worktree.path)
                            .canonicalize()
                            .as_ref()
                            .is_ok_and(|path| path == &cwd)
                });
        Ok(Self {
            id,
            path: project.path,
            review,
            repository: Repository::discover(&root),
        })
    }

    pub(super) fn sharing(&self, wb: &Workbench) -> Result<Sharing> {
        let project = wb.project(&self.id)?;
        if project.path != self.path {
            return Err(OUTSIDE_PROJECT.into());
        }
        Ok(wb.memory_sharing_launch(&project, self.review))
    }
}

fn canonical(path: impl AsRef<Path>) -> Result<PathBuf> {
    path.as_ref().canonicalize().map_err(|_| OUTSIDE_PROJECT.into())
}
