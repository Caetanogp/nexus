//! The confirmed delete of a session's worktree: the person said yes, so nothing in the folder stops it.
//!
//! `git worktree remove --force` alone still refuses a locked worktree, a folder whose `.git` no longer points back
//! (moved or copied by hand), or a worktree git half removed. Each is handled here: twice `--force` for the lock,
//! `unlock` then `prune` for a missing folder, and as a last resort the folder itself is removed. That last step runs
//! only on a folder [`own_linked_worktree`] proves is one of the repository's linked worktrees, never on the
//! project's own checkout or a folder around it.

use std::path::{Path, PathBuf};

use super::{changing_worktrees, git};

/// Removes the worktree at `dir` of repository `repo`, whatever it holds: uncommitted changes, untracked files, a
/// lock. A missing folder is pruned. Fails only when the folder stays, saying why.
pub(crate) fn force_drop_worktree(repo: &Path, dir: &Path) -> Result<(), String> {
    let path = dir.to_string_lossy();
    changing_worktrees(repo, || {
        // A lock keeps `prune` from forgetting a missing folder; a second `--force` covers a present one.
        let _ = git(repo, &["worktree", "unlock", path.as_ref()]);
        if !dir.exists() {
            return git(repo, &["worktree", "prune"]).map(drop);
        }
        let Err(error) = git(repo, &["worktree", "remove", "--force", "--force", path.as_ref()]) else {
            return Ok(());
        };
        if !dir.exists() {
            return git(repo, &["worktree", "prune"]).map(drop);
        }
        own_linked_worktree(repo, dir).map_err(|guard| format!("{error} ({guard})"))?;
        std::fs::remove_dir_all(dir).map_err(|removing| format!("{error} ({removing})"))?;
        git(repo, &["worktree", "prune"]).map(drop)
    })
}

/// Succeeds only when `dir` is one of `repo`'s linked worktrees: its `.git` is a file naming a folder under the
/// repository's `worktrees/`, and it is neither the project's checkout nor a folder that holds it. The guard before
/// any folder is removed by hand.
pub(crate) fn own_linked_worktree(repo: &Path, dir: &Path) -> Result<(), String> {
    let refuse = |why: &str| Err(format!("{} is not this session's worktree: {why}", dir.display()));
    let (Ok(dir), Ok(repo)) = (dir.canonicalize(), repo.canonicalize()) else {
        return refuse("it can't be read");
    };
    if repo.starts_with(&dir) {
        return refuse("it is or holds the project's folder");
    }
    let top = git(&repo, &["rev-parse", "--show-toplevel"]).map(PathBuf::from);
    if let Ok(top) = top.and_then(|top| top.canonicalize().map_err(|error| error.to_string()))
        && top.starts_with(&dir)
    {
        return refuse("it is or holds the project's checkout");
    }
    let dot_git = dir.join(".git");
    // A main checkout has a `.git` folder; only a linked worktree has a `.git` file.
    if !dot_git.is_file() {
        return refuse("it is not a linked worktree");
    }
    let Some(target) = std::fs::read_to_string(&dot_git)
        .ok()
        .and_then(|text| {
            text.trim()
                .strip_prefix("gitdir:")
                .map(|target| dir.join(target.trim()))
        })
        .and_then(|target| target.canonicalize().ok())
    else {
        return refuse("its .git names no folder");
    };
    let common = git(&repo, &["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .ok()
        .and_then(|common| PathBuf::from(common).canonicalize().ok());
    match common {
        Some(common) if target.starts_with(common.join("worktrees")) => Ok(()),
        _ => refuse("its .git belongs to another repository"),
    }
}

#[cfg(test)]
#[path = "force_remove_tests.rs"]
mod tests;
