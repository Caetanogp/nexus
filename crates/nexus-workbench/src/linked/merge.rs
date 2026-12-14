//! A subsession's work back into its parent (board P4, and P1 steps 5-6): merge its branch into the branch checked out
//! where the parent works ([`Workbench::merge_subsession`]), drop it ([`Workbench::discard_subsession`]), or keep one
//! attempt of a fan-out and drop the others ([`Workbench::keep_subsession`]). The desktop's result and compare cards
//! call them through `wb_subsession_merge`, `wb_subsession_discard` and `wb_subsession_keep`. Agents already have git,
//! so they get no tool for it.
//!
//! A merge never leaves the parent's folder mid-merge. It is refused before git runs when the parent's agent is in a
//! turn, when the parent's folder has tracked changes it did not commit or a merge of its own under way, when the
//! subsession is in a turn, or when the subsession left work uncommitted (a merge of its branch would leave that out).
//! Untracked files in the parent's folder do not refuse it: when the merge would overwrite one, git refuses before it
//! changes anything. On a conflict the merge is aborted (`git merge --abort`) and the conflicting paths come back
//! ([`MergeOutcome::Conflict`]). The merge commit names the subsession, and a notice in the parent's log says so.
//!
//! A discard stops the subsession (and the ones it started) if it runs, with no halt, then archives it as the archive
//! path does: its worktree then follows the cleanup rules, and its branch is kept for them.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::event::{ThreadSummary, WbEvent};
use crate::store::ThreadRecord;
use crate::{Result, ThreadPatch, Workbench, git};

/// One merge at a time on this computer: two into one folder at once would trip over each other's index.
static MERGING: Mutex<()> = Mutex::new(());

/// What a merge did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MergeOutcome {
    /// The subsession's branch is merged: `commit` is the merge commit on `into`.
    #[serde(rename_all = "camelCase")]
    Merged {
        branch: String,
        into: String,
        commit: String,
    },
    /// `into` already has every commit of the subsession's branch: nothing to merge.
    #[serde(rename_all = "camelCase")]
    UpToDate { branch: String, into: String },
    /// The merge conflicted in `paths`, and was aborted: the parent's folder is as it was.
    #[serde(rename_all = "camelCase")]
    Conflict {
        branch: String,
        into: String,
        paths: Vec<String>,
    },
}

/// What "Keep this one" did: the kept attempt's merge, and the siblings it archived (none after a conflict).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    pub merge: MergeOutcome,
    pub discarded: Vec<String>,
}

/// The merge commit's message: it names the subsession and its branch.
pub fn merge_message(title: &str, branch: &str) -> String {
    format!("Merge subsession \"{title}\" ({branch})")
}

/// The notice the parent's log gets after a merge.
pub fn merged_notice(title: &str, branch: &str, into: &str) -> String {
    format!("Merged subsession \"{title}\" ({branch}) into {into}.")
}

/// Where a merge goes: the folder where the parent works, and the repository the subsession's branch lives in, which
/// must be the same one.
struct Target {
    dir: PathBuf,
    branch: String,
    child_dir: Option<PathBuf>,
    title: String,
}

impl Workbench {
    /// Merges subsession `child_id`'s branch into the branch checked out where its parent works: the parent's
    /// worktree, else the repository the subsession's worktree was made from (its project's folder, or the repository
    /// chosen in a folder of several). Refusals change nothing; a conflict is aborted. See the module's doc.
    pub async fn merge_subsession(&self, child_id: &str) -> Result<MergeOutcome> {
        self.checkpoint_written(child_id).await;
        let child = self.record(child_id)?;
        let target = self.merge_target(&child)?;
        let outcome = tokio::task::spawn_blocking(move || merge_into(&target))
            .await
            .map_err(|error| error.to_string())??;
        if let MergeOutcome::Merged { branch, into, .. } = &outcome
            && let Some(parent) = child.summary.parent_thread_id.as_deref()
        {
            let text = merged_notice(&child.summary.title, branch, into);
            if let Err(error) = self.append(parent, WbEvent::Notice { text }) {
                eprintln!("nexus-workbench: {parent}: {error}");
            }
        }
        Ok(outcome)
    }

    /// Drops subsession `child_id`: stops it and the sessions it started if they run, with no halt, then archives it.
    /// The person can restore it from the archive. True when its agent's process was running.
    pub fn discard_subsession(&self, child_id: &str) -> Result<bool> {
        let child = self.record(child_id)?;
        if child.summary.parent_thread_id.is_none() {
            return Err("This session is not a subsession.".into());
        }
        let running = self.is_live(child_id);
        self.stop_tree(child_id, None)?;
        if !child.summary.archived {
            self.update(
                child_id,
                ThreadPatch {
                    archived: Some(true),
                    ..ThreadPatch::default()
                },
            )?;
        }
        Ok(running)
    }

    /// "Keep this one": merges attempt `child_id` into its parent, then discards its siblings of the same fan-out
    /// (same parent, `group_id` and task, [`siblings`]) that are not archived yet. After a conflict nothing is
    /// discarded.
    pub async fn keep_subsession(&self, child_id: &str) -> Result<Kept> {
        let merge = self.merge_subsession(child_id).await?;
        if matches!(merge, MergeOutcome::Conflict { .. }) {
            return Ok(Kept {
                merge,
                discarded: vec![],
            });
        }
        let child = self.record(child_id)?.summary;
        let mut discarded = Vec::new();
        for sibling in siblings(&self.threads()?, &child, |id| self.first_task(id)) {
            match self.discard_subsession(&sibling) {
                Ok(_) => discarded.push(sibling),
                Err(error) => eprintln!("nexus-workbench: {sibling}: {error}"),
            }
        }
        Ok(Kept { merge, discarded })
    }

    /// The task subsession `id` was started on: its first message's text, the prompt its parent's `start_session`
    /// gave, trimmed. None while its log has none (it is still being set up), or it can't be read.
    fn first_task(&self, id: &str) -> Option<String> {
        // Its first message comes right after its setup's events: a short read finds it.
        const FIRST_EVENTS: usize = 64;
        self.reader()
            .event_texts_after(id, 0, FIRST_EVENTS)
            .ok()?
            .into_iter()
            .filter_map(|event| serde_json::from_str::<WbEvent>(&event.body).ok())
            .find_map(|event| match event {
                WbEvent::User { text, .. } => Some(text.trim().to_string()),
                _ => None,
            })
    }

    /// Whether session `id`'s agent is in a turn: running, starting, or waiting on an approval.
    fn in_turn(&self, id: &str) -> Result<bool> {
        let live = self.live(id).is_some_and(|live| !live.state().turns.is_empty());
        Ok(live || self.record(id)?.summary.status.busy())
    }

    /// Checks everything a merge of `child` needs that git does not check itself, and finds where it goes.
    fn merge_target(&self, child: &ThreadRecord) -> Result<Target> {
        let summary = &child.summary;
        let parent_id = summary
            .parent_thread_id
            .as_deref()
            .ok_or_else(|| "This session is not a subsession.".to_string())?;
        if summary.cross_project {
            return Err(
                "This subsession works in another project: its branch is not in its parent's repository.".into(),
            );
        }
        let worktree = summary.worktree.as_ref().ok_or_else(|| {
            "This subsession has no branch of its own to merge: it works in its project's folder.".to_string()
        })?;
        if worktree.review.is_some() {
            return Err("This subsession reviews a pull request: it has no branch of its own to merge.".into());
        }
        if self.in_turn(&summary.id)? {
            return Err(format!(
                "\"{}\" is still working. Wait for its turn to end, or stop it, then merge.",
                summary.title
            ));
        }
        let parent = self.record(parent_id)?;
        if self.in_turn(parent_id)? {
            return Err("The parent's agent is in a turn. Merge once its turn ends, or stop it first.".into());
        }
        let child_project = self
            .store()
            .project(&summary.project_id)?
            .ok_or_else(|| "This subsession's project is no longer open.".to_string())?;
        let repository = crate::worktree_repo(Path::new(&child_project.path), Path::new(&worktree.path));
        let dir = match &parent.summary.worktree {
            Some(own) if own.removed => {
                return Err("The parent's worktree was removed: there is no folder to merge into.".into());
            }
            Some(own) => {
                let parent_project = self
                    .store()
                    .project(&parent.summary.project_id)?
                    .ok_or_else(|| "The parent's project is no longer open.".to_string())?;
                let own_repository = crate::worktree_repo(Path::new(&parent_project.path), Path::new(&own.path));
                if !same_folder(&own_repository, &repository) {
                    return Err(
                        "The parent works in another repository than this subsession: its branch is not there.".into(),
                    );
                }
                PathBuf::from(&own.path)
            }
            None => repository,
        };
        Ok(Target {
            dir,
            branch: worktree.branch.clone(),
            child_dir: (!worktree.removed).then(|| PathBuf::from(&worktree.path)),
            title: summary.title.clone(),
        })
    }
}

/// `child`'s siblings in its fan-out that are not archived: the same parent, the same `group_id`, and the same task
/// (`task`: a session's first prompt, as its parent gave it). One turn may start several subsessions on different tasks;
/// only those on one task are attempts at it. None when it has no group, or no task is known.
pub fn siblings(
    threads: &[ThreadSummary],
    child: &ThreadSummary,
    task: impl Fn(&str) -> Option<String>,
) -> Vec<String> {
    let Some(group) = child.group_id.as_deref() else {
        return vec![];
    };
    let Some(own) = task(&child.id) else {
        return vec![];
    };
    threads
        .iter()
        .filter(|other| {
            other.id != child.id
                && !other.archived
                && other.parent_thread_id == child.parent_thread_id
                && other.group_id.as_deref() == Some(group)
        })
        .filter(|other| task(&other.id).as_deref() == Some(own.as_str()))
        .map(|other| other.id.clone())
        .collect()
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    real(a) == real(b)
}

/// Whether a merge is under way in `dir`.
fn merging(dir: &Path) -> bool {
    git::git(dir, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).is_ok_and(|head| !head.is_empty())
}

/// The merge itself, on a blocking thread: the checks only git can answer, then `git merge --no-ff`.
fn merge_into(target: &Target) -> Result<MergeOutcome> {
    let _one = MERGING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Target {
        dir,
        branch,
        child_dir,
        title,
    } = target;
    git::check_ref_arg("branch", branch)?;
    if let Some(child_dir) = child_dir.as_deref().filter(|dir| dir.exists()) {
        let left = git::uncommitted(child_dir)?;
        if left.files > 0 {
            return Err(format!(
                "\"{title}\" left work it did not commit ({} {}). Ask it to commit, then merge.",
                left.files,
                if left.files == 1 { "file" } else { "files" }
            ));
        }
    }
    if !dir.exists() {
        return Err("The parent's folder is gone.".into());
    }
    let into = git::checked_out(dir).ok_or_else(|| {
        "The parent's folder has no branch checked out (a detached HEAD). Check one out, then merge.".to_string()
    })?;
    if &into == branch {
        return Err(format!("The parent's folder has {branch} itself checked out."));
    }
    if merging(dir) {
        return Err("A merge is already under way in the parent's folder. Finish or abort it first.".into());
    }
    let changed = git::git(dir, &["diff-index", "--name-only", "HEAD", "--"])?;
    let changed = changed.lines().filter(|line| !line.is_empty()).count();
    if changed > 0 {
        return Err(format!(
            "The parent's folder has uncommitted changes in {changed} {}. Commit or stash them, then merge.",
            if changed == 1 { "file" } else { "files" }
        ));
    }
    let local = format!("refs/heads/{branch}");
    let tip = git::git(dir, &["rev-parse", "-q", "--verify", &format!("{local}^{{commit}}")])
        .map_err(|_| format!("The branch {branch} is gone."))?;
    if git::git(dir, &["merge-base", "--is-ancestor", &tip, "HEAD"]).is_ok() {
        return Ok(MergeOutcome::UpToDate {
            branch: branch.clone(),
            into,
        });
    }
    let message = merge_message(title, branch);
    match git::git(dir, &["merge", "--no-ff", "--no-edit", "-m", &message, &local]) {
        Ok(_) => {
            let commit = git::git(dir, &["rev-parse", "HEAD"])?;
            Ok(MergeOutcome::Merged {
                branch: branch.clone(),
                into,
                commit,
            })
        }
        Err(error) => {
            let paths: Vec<String> = git::git(dir, &["diff", "--name-only", "--diff-filter=U"])
                .unwrap_or_default()
                .lines()
                .filter(|line| !line.is_empty())
                .map(String::from)
                .collect();
            abort(dir)?;
            if paths.is_empty() {
                Err(format!("git refused the merge: {error}"))
            } else {
                Ok(MergeOutcome::Conflict {
                    branch: branch.clone(),
                    into,
                    paths,
                })
            }
        }
    }
}

/// Leaves `dir` as it was before a merge that failed: `git merge --abort`, else `git reset --merge`.
fn abort(dir: &Path) -> Result<()> {
    if !merging(dir) {
        return Ok(());
    }
    if git::git(dir, &["merge", "--abort"]).is_ok() && !merging(dir) {
        return Ok(());
    }
    git::git(dir, &["reset", "--merge"]).map(|_| ()).map_err(|error| {
        format!("The merge failed and could not be undone: {error}. Run git merge --abort in the parent's folder.")
    })
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
