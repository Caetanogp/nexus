//! The project's other repositories, cloned beside the primary at the same time ([`clone_siblings`]).

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;

use super::{Fetch, Setup, SiblingAuth, plan_at};
use crate::clone::{self, GithubAuth, Progress};

/// How many clones run at the same time: enough for a usual project, few enough for a small machine's network.
pub(super) const AT_ONCE: usize = 4;

/// One sibling with a plan and a token.
struct Job<'a> {
    index: usize,
    repo: &'a str,
    plan: clone::Plan,
    auth: &'a GithubAuth,
}

/// Clones the project's other repositories beside the primary, in `parent` (`~` or `~/<project folder>`), at most
/// [`AT_ONCE`] at the same time. Siblings with one folder clone one after another, in their order, as before: a later
/// one finds the folder taken only when an earlier clone is there. Each folder is saved before git starts. One that
/// fails is left out with why, in the siblings' order, and the others go on.
pub(super) fn clone_siblings(
    setup: &Setup,
    siblings: &[SiblingAuth],
    parent: &str,
    home: &Path,
    path: &str,
    fetch: Fetch,
) {
    let mut failed: Vec<Option<String>> = vec![None; siblings.len()];
    let mut groups: Vec<Vec<Job>> = Vec::new();
    for (index, sibling) in siblings.iter().enumerate() {
        match job(index, sibling) {
            Ok(job) => match groups.iter_mut().find(|group| group[0].plan.name == job.plan.name) {
                Some(group) => group.push(job),
                None => groups.push(vec![job]),
            },
            Err(reason) => failed[index] = Some(reason),
        }
    }
    let workers = AT_ONCE.min(groups.len());
    let queue = Mutex::new(VecDeque::from(groups));
    let results = Mutex::new(Vec::new());
    let running = Running::new(setup);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    // Taken alone: the queue's lock must not stay held while git runs.
                    let next = lock(&queue).pop_front();
                    let Some(group) = next else { break };
                    for job in group {
                        let result = clone_one(setup, &running, &job, parent, home, path, fetch);
                        lock(&results).push((job.index, result));
                    }
                }
            });
        }
    });
    for (index, result) in results.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner()) {
        if let Err(reason) = result {
            failed[index] = Some(reason);
        }
    }
    for (sibling, reason) in siblings.iter().zip(failed) {
        if let Some(reason) = reason {
            setup.leave_out(&sibling.repo, reason);
        }
    }
}

/// A sibling's plan and token, or why it has none. Checked before any clone starts.
fn job(index: usize, sibling: &SiblingAuth) -> Result<Job<'_>, String> {
    let repo = sibling.repo.as_str();
    let plan = plan_at(repo, &sibling.checkout)?;
    let auth = sibling.auth.as_ref().map_err(String::clone)?;
    Ok(Job {
        index,
        repo,
        plan,
        auth,
    })
}

/// Clones one sibling into its folder, saved before git starts.
fn clone_one(
    setup: &Setup,
    running: &Running,
    job: &Job,
    parent: &str,
    home: &Path,
    path: &str,
    fetch: Fetch,
) -> Result<(), String> {
    let dest = clone::destination(parent, &job.plan.name, home)?;
    setup.sibling_at(&dest);
    running.start(job.repo);
    let report = |progress: Progress| running.report(job.repo, progress);
    let result = fetch(&job.plan, &dest, path, job.auth, &report);
    running.stop(job.repo);
    result
}

/// The clones that run now, each with git's last progress, so that the progress tells the truth: git's own progress
/// while one runs, and the repositories' names while several run.
struct Running<'a> {
    setup: &'a Setup,
    repos: Mutex<Vec<(String, Option<Progress>)>>,
}

impl<'a> Running<'a> {
    fn new(setup: &'a Setup) -> Self {
        Running {
            setup,
            repos: Mutex::new(Vec::new()),
        }
    }

    fn start(&self, repo: &str) {
        let mut repos = lock(&self.repos);
        repos.push((repo.to_string(), None));
        self.show(&repos);
    }

    fn stop(&self, repo: &str) {
        let mut repos = lock(&self.repos);
        if let Some(at) = repos.iter().position(|(running, _)| running == repo) {
            repos.remove(at);
        }
        if !repos.is_empty() {
            self.show(&repos);
        }
    }

    fn report(&self, repo: &str, progress: Progress) {
        let mut repos = lock(&self.repos);
        if let Some((_, last)) = repos.iter_mut().find(|(running, _)| running == repo) {
            *last = Some(progress);
        }
        self.show(&repos);
    }

    /// One clone: git's last progress for it, or its name before git says anything. Several: their names.
    fn show(&self, repos: &[(String, Option<Progress>)]) {
        let progress = match repos {
            [(_, Some(last))] => last.clone(),
            _ => {
                let names: Vec<&str> = repos.iter().map(|(repo, _)| repo.as_str()).collect();
                Progress::stage(&format!("Cloning {}", names.join(", ")))
            }
        };
        self.setup.progress(progress);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
#[path = "siblings_tests.rs"]
mod tests;
