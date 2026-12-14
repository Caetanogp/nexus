//! Local mode's clones (design `pag_efI7bKnKBTc3`, L-CLONING): the repositories New project picked, cloned one at a time
//! into the project's folder as `<folder>/<name>`, with this computer's git and the person's GitHub CLI
//! (`nexus_workbench::clone`, the clone form's own steps). A clone is only a folder in the project: the workbench adds
//! no project for it. The dialog runs them (`workspace/new_project_clone.rs`); this holds where each one stands.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use nexus_workbench::clone;

/// Where one repository's clone stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloneState {
    Waiting,
    /// Git's stage, and how far as a percentage when git says.
    Running {
        stage: String,
        percent: Option<u8>,
    },
    Done,
    /// Why it failed; nothing of it stays in the folder.
    Failed(String),
}

/// One picked repository: its key (`LinkedRepo::key`), its `owner/name` and its clone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoClone {
    pub key: String,
    pub full_name: String,
    pub state: CloneState,
}

/// The project's folder and its repositories' clones, in the order they were picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalClones {
    pub folder: PathBuf,
    pub repos: Vec<RepoClone>,
}

impl LocalClones {
    /// Every repository waits; `repos` is each one's key and `owner/name`.
    pub fn new(folder: PathBuf, repos: impl IntoIterator<Item = (String, String)>) -> Self {
        let repos = repos
            .into_iter()
            .map(|(key, full_name)| RepoClone {
                key,
                full_name,
                state: CloneState::Waiting,
            })
            .collect();
        Self { folder, repos }
    }

    /// The next one to clone.
    pub fn next(&self) -> Option<usize> {
        self.repos.iter().position(|repo| repo.state == CloneState::Waiting)
    }

    /// Whether a clone runs or waits to.
    pub fn busy(&self) -> bool {
        self.repos
            .iter()
            .any(|repo| matches!(repo.state, CloneState::Waiting | CloneState::Running { .. }))
    }

    pub fn failed(&self) -> usize {
        self.repos
            .iter()
            .filter(|repo| matches!(repo.state, CloneState::Failed(_)))
            .count()
    }

    pub fn all_done(&self) -> bool {
        self.repos.iter().all(|repo| repo.state == CloneState::Done)
    }

    /// Retry: each failed one waits again; the ones cloned stay.
    pub fn retry(&mut self) {
        for repo in &mut self.repos {
            if matches!(repo.state, CloneState::Failed(_)) {
                repo.state = CloneState::Waiting;
            }
        }
    }

    pub fn state(&self, key: &str) -> Option<&CloneState> {
        self.repos.iter().find(|repo| repo.key == key).map(|repo| &repo.state)
    }

    /// The footer's step: "Cloning acme/api (2 of 3): Receiving objects 45%".
    pub fn step(&self) -> Option<String> {
        let (index, repo) = self
            .repos
            .iter()
            .enumerate()
            .find(|(_, repo)| matches!(repo.state, CloneState::Running { .. }))?;
        let CloneState::Running { stage, percent } = &repo.state else {
            return None;
        };
        let count = if self.repos.len() > 1 {
            format!(" ({} of {})", index + 1, self.repos.len())
        } else {
            String::new()
        };
        let percent = percent.map(|percent| format!(" {percent}%")).unwrap_or_default();
        Some(format!("Cloning {}{count}: {stage}{percent}", repo.full_name))
    }
}

/// Clones `owner/name` into `<folder>/<name>`, telling git's progress as it goes (stage, percent).
pub type Cloner = Arc<dyn Fn(&str, &Path, &(dyn Fn(String, Option<u8>) + Sync)) -> Result<(), String> + Send + Sync>;

/// This computer's git, with the agents' `PATH` (`agent_path`, read at each clone) to find `gh` for a private
/// repository. A folder that already holds the repository's clone counts as cloned, so making the project again in the
/// same folder does not fail.
pub fn git_cloner(agent_path: impl Fn() -> String + Send + Sync + 'static) -> Cloner {
    Arc::new(move |full_name, folder, progress| {
        let source = clone::parse(full_name)?;
        let path = agent_path();
        let plan = clone::plan(&source, &path)?;
        if folder.join(&plan.name).join(".git").exists() {
            return Ok(());
        }
        let dest = clone::destination(&folder.to_string_lossy(), &plan.name, folder)?;
        clone::clone(&plan, &dest, &path, &|step| progress(step.stage, step.percent))
    })
}

#[cfg(test)]
#[path = "local_clone_tests.rs"]
mod tests;
