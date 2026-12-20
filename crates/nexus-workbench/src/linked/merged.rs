//! A subsession archives itself once its parent's branch holds its work (the spec's "Settle"): its branch has commits
//! of its own (it moved since it was made, by its reflog), its worktree has nothing uncommitted, and its branch's head
//! is an ancestor of the parent's branch, in the parent's repository. Its worktree then follows the cleanup rules
//! (cleanup.rs), as any archived session's does. The reflog, not the base or the last measure, tells a branch with work
//! from one with none: a parent working on the base branch itself takes the child's commits into that base when it
//! merges, and the next measure against that base finds nothing.
//!
//! Checked when the parent's turn ends, since the parent's agent merges a child with git during its turn, so the child
//! leaves the list as soon as that turn is over; and on each cleanup sweep, which catches a merge the person made
//! outside a turn (in a terminal) before the worktree rules run. A merge archives a subsession once
//! ([`Aside::merged_head`](crate::snooze::Aside::merged_head)): one the person restores from the archive stays, and so
//! does one the person pinned or keeps in the list. A busy subsession, one with subsessions of its own still out, a
//! review checkout and a subsession in another repository are never archived by a merge. A squash merge leaves no
//! ancestor, so it archives nothing here: the pull request rules cover it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::event::ThreadSummary;
use crate::store::ThreadRecord;
use crate::{ThreadPatch, Workbench, git, process};

/// Whether `child` may archive itself because its branch merged into its parent's: a subsession with its own
/// worktree, not archived, pinned, kept in the list, busy, a side chat or a review, never archived by a merge before,
/// with no subsession of its own still out (`open_children`). Whether its branch has commits of its own is git's to
/// say ([`has_own_commits`]).
pub fn may_archive_merged(child: &ThreadSummary, open_children: bool) -> bool {
    let Some(worktree) = &child.worktree else {
        return false;
    };
    child.parent_thread_id.is_some()
        && !child.archived
        && !child.pinned
        && !child.side_chat
        && !child.aside.keep_listed
        && child.aside.merged_head.is_none()
        && !child.status.busy()
        && !worktree.removed
        && worktree.review.is_none()
        && !open_children
}

/// The head of branch `branch` when branch `into` holds it, read with git in `repo`. None when it does not, or a
/// branch is missing.
pub fn merged_head(repo: &Path, branch: &str, into: &str) -> Result<Option<String>, String> {
    let commit = |name: &str| {
        git::git(
            repo,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{name}^{{commit}}"),
            ],
        )
        .ok()
        .filter(|sha| !sha.is_empty())
    };
    let (Some(head), Some(target)) = (commit(branch), commit(into)) else {
        return Ok(None);
    };
    Ok(is_ancestor(repo, &head, &target)?.then_some(head))
}

/// Whether branch `branch` moved from the commit it was made at to `head`: its first reflog entry, read with git in
/// `repo`. A branch with no commits of its own is an ancestor of the branch it came from, and must not count as merged.
/// False when git kept no reflog for it.
pub fn has_own_commits(repo: &Path, branch: &str, head: &str) -> bool {
    match git::git(
        repo,
        &["reflog", "show", "--format=%H", &format!("refs/heads/{branch}"), "--"],
    ) {
        Ok(log) => log
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty())
            .is_some_and(|made| made != head),
        Err(_) => false,
    }
}

/// `git merge-base --is-ancestor`: its exit status 1 is a plain no.
fn is_ancestor(repo: &Path, commit: &str, of: &str) -> Result<bool, String> {
    match git::git(repo, &["merge-base", "--is-ancestor", commit, of]) {
        Ok(_) => Ok(true),
        Err(error) if error.is_empty() => Ok(false),
        Err(error) => Err(error),
    }
}

/// The repository and branch a subsession's work merges into: its parent's worktree's, else the branch checked out in
/// its parent's project folder. None when the parent's worktree is gone.
fn parent_target(parent: &ThreadSummary, project: &str) -> Option<(PathBuf, String)> {
    match &parent.worktree {
        Some(worktree) if worktree.removed => None,
        Some(worktree) => Some((
            crate::worktree_repo(Path::new(project), Path::new(&worktree.path)),
            git::branch(Path::new(&worktree.path)).unwrap_or_else(|| worktree.branch.clone()),
        )),
        None => git::branch(Path::new(project)).map(|branch| (PathBuf::from(project), branch)),
    }
}

/// A path as compared: real when it exists.
fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// What one candidate needs for its git check, read before it goes off the runtime.
struct Check {
    id: String,
    repo: PathBuf,
    dir: PathBuf,
    branch: String,
    into: String,
}

impl Check {
    /// Its head, when its parent's branch holds it and its worktree has nothing more: no uncommitted change, and the
    /// branch still checked out there.
    fn run(&self) -> Option<String> {
        let head = match merged_head(&self.repo, &self.branch, &self.into) {
            Ok(head) => head?,
            Err(error) => {
                eprintln!("nexus-workbench: {}: merged into its parent? {error}", self.id);
                return None;
            }
        };
        if !has_own_commits(&self.repo, &self.branch, &head) {
            return None;
        }
        if self.dir.exists() {
            if git::head_commit(&self.dir).as_deref() != Some(head.as_str()) {
                return None;
            }
            if git::uncommitted(&self.dir).map_or(true, |stat| stat.files > 0) {
                return None;
            }
        }
        Some(head)
    }
}

impl Workbench {
    /// Archives each subsession of `parent_id` whose branch the parent's branch now holds ([`may_archive_merged`],
    /// [`merged_head`]), stopping its idle agent first, with no halt, as `archive_session` does. Returns the ids it
    /// archived. A child it can't check or archive is left as it was, and said in the log.
    pub async fn archive_merged_children(&self, parent_id: &str) -> crate::Result<Vec<String>> {
        let Some(parent) = self.reader().thread(parent_id)? else {
            return Ok(Vec::new());
        };
        let Some(parent_project) = self.store().project(&parent.summary.project_id)? else {
            return Ok(Vec::new());
        };
        let Some((repo, into)) = parent_target(&parent.summary, &parent_project.path) else {
            return Ok(Vec::new());
        };
        let mut checks = Vec::new();
        for child in self.reader().children(parent_id)? {
            if !self.merge_may_archive(&child)? {
                continue;
            }
            let Some(worktree) = &child.summary.worktree else {
                continue;
            };
            let child_project = if child.summary.project_id == parent.summary.project_id {
                parent_project.path.clone()
            } else {
                match self.store().project(&child.summary.project_id)? {
                    Some(project) => project.path,
                    None => continue,
                }
            };
            // Only a branch of the parent's own repository can merge into the parent's branch.
            let child_repo = crate::worktree_repo(Path::new(&child_project), Path::new(&worktree.path));
            if real(&child_repo) != real(&repo) {
                continue;
            }
            checks.push(Check {
                id: child.summary.id.clone(),
                repo: repo.clone(),
                dir: PathBuf::from(&worktree.path),
                branch: worktree.branch.clone(),
                into: into.clone(),
            });
        }
        if checks.is_empty() {
            return Ok(Vec::new());
        }
        let merged = nexus_task::spawn_blocking(move || {
            checks
                .into_iter()
                .filter_map(|check| check.run().map(|head| (check.id, head)))
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|error| error.to_string())?;
        let mut archived = Vec::new();
        for (id, head) in merged {
            match self.archive_merged_child(&id, head).await {
                Ok(true) => archived.push(id),
                Ok(false) => {}
                Err(error) => eprintln!("nexus-workbench: {id}: archiving it after its merge: {error}"),
            }
        }
        Ok(archived)
    }

    /// Whether `child` may archive itself now: the rule, read again from its row, and no side chat of it running.
    fn merge_may_archive(&self, child: &ThreadRecord) -> crate::Result<bool> {
        let open_children = self
            .reader()
            .children(&child.summary.id)?
            .iter()
            .any(|below| !below.summary.archived);
        Ok(may_archive_merged(&child.summary, open_children) && !self.side_chat_live(&child.summary.id))
    }

    /// Archives `id`, merged at `head`, when the rule still holds (a turn may have started during the git check):
    /// marks the merge, stops its idle agent, then archives it. False when it no longer may. Its agent's end is awaited a
    /// moment, so the cleanup rules that follow find it ended and can remove its worktree.
    async fn archive_merged_child(&self, id: &str, head: String) -> crate::Result<bool> {
        let Some(record) = self.reader().thread(id)? else {
            return Ok(false);
        };
        if !self.merge_may_archive(&record)? {
            return Ok(false);
        }
        // Not activity: the session keeps its place.
        self.change_at(id, false, |record| record.summary.aside.merged_head = Some(head))?;
        let live = self.is_live(id);
        if live {
            self.stop_tree(id, None)?;
        }
        self.update(
            id,
            ThreadPatch {
                archived: Some(true),
                ..ThreadPatch::default()
            },
        )?;
        let deadline = Instant::now() + process::GRACE + process::TERM_GRACE;
        while live && self.is_live(id) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok(true)
    }

    /// The cleanup sweep's part: [`Workbench::archive_merged_children`] for every session in this scope with a
    /// subsession that may archive itself.
    pub(crate) async fn archive_merged_subsessions(&self) {
        let threads = match self.threads() {
            Ok(threads) => threads,
            Err(error) => {
                eprintln!("nexus-workbench: merged subsessions: {error}");
                return;
            }
        };
        let mut parents: Vec<String> = threads
            .iter()
            .filter(|thread| may_archive_merged(thread, false))
            .filter_map(|thread| thread.parent_thread_id.clone())
            .collect();
        parents.sort();
        parents.dedup();
        for parent in parents {
            if let Err(error) = self.archive_merged_children(&parent).await {
                eprintln!("nexus-workbench: {parent}: merged subsessions: {error}");
            }
        }
    }

    /// After `thread_id`'s turn: its agent may have merged a subsession's branch. Checked off the turn's path, and only
    /// when it has a subsession that may archive itself.
    pub(crate) fn after_turn_merges(&self, thread_id: &str) {
        let waiting = match self.reader().children(thread_id) {
            Ok(children) => children.iter().any(|child| may_archive_merged(&child.summary, false)),
            Err(error) => {
                eprintln!("nexus-workbench: {thread_id}: {error}");
                false
            }
        };
        if !waiting {
            return;
        }
        let this = self.clone();
        let id = thread_id.to_string();
        nexus_task::spawn(async move {
            if let Err(error) = this.archive_merged_children(&id).await {
                eprintln!("nexus-workbench: {id}: merged subsessions: {error}");
            }
        });
    }
}

#[cfg(test)]
mod tests;
