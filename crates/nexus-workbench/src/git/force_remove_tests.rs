use std::path::{Path, PathBuf};

use super::{force_drop_worktree, own_linked_worktree};
use crate::git::{add_worktree, git};

/// A repository with one commit and a tracked file, in a fresh folder: (root, repo).
fn repo(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("nexus-force-{name}-{}", uuid::Uuid::new_v4().simple()));
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap_or_else(|e| panic!("{e}"));
    run(&repo, &["init", "--quiet", "--initial-branch", "main"]);
    std::fs::write(repo.join("kept.txt"), "the project's own file\n").unwrap_or_else(|e| panic!("{e}"));
    run(&repo, &["add", "."]);
    run(
        &repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "--quiet",
            "-m",
            "one",
        ],
    );
    (root, repo)
}

fn run(dir: &Path, args: &[&str]) -> String {
    git(dir, args).unwrap_or_else(|e| panic!("{e}"))
}

/// A session worktree with an edited tracked file and an untracked one.
fn dirty_worktree(repo: &Path, dir: &Path, branch: &str) {
    add_worktree(repo, dir, branch, "main").unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(dir.join("kept.txt"), "edited\n").unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(dir.join("new.txt"), "untracked\n").unwrap_or_else(|e| panic!("{e}"));
}

fn listed(repo: &Path, dir: &Path) -> bool {
    run(repo, &["worktree", "list", "--porcelain"]).contains(&dir.to_string_lossy().to_string())
}

fn project_untouched(repo: &Path) {
    assert!(repo.join(".git").is_dir(), "the project's .git stays");
    assert_eq!(
        std::fs::read_to_string(repo.join("kept.txt")).unwrap_or_default(),
        "the project's own file\n"
    );
}

#[test]
fn a_dirty_locked_worktree_goes_and_its_branch_and_the_project_stay() {
    let (root, repo) = repo("dirty");
    let dir = root.join("worktrees/repo/nexus-a");
    dirty_worktree(&repo, &dir, "nexus/a");
    run(&repo, &["worktree", "lock", &dir.to_string_lossy()]);
    force_drop_worktree(&repo, &dir).unwrap_or_else(|e| panic!("{e}"));
    assert!(!dir.exists());
    assert!(!listed(&repo, &dir));
    assert!(git(&repo, &["rev-parse", "--verify", "--quiet", "refs/heads/nexus/a"]).is_ok());
    project_untouched(&repo);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_missing_locked_worktree_is_pruned() {
    let (root, repo) = repo("missing");
    let dir = root.join("worktrees/repo/nexus-b");
    dirty_worktree(&repo, &dir, "nexus/b");
    run(&repo, &["worktree", "lock", &dir.to_string_lossy()]);
    std::fs::remove_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    force_drop_worktree(&repo, &dir).unwrap_or_else(|e| panic!("{e}"));
    assert!(!listed(&repo, &dir));
    project_untouched(&repo);
    let _ = std::fs::remove_dir_all(&root);
}

/// Moved by hand, the folder's `.git` still names its entry, but git no longer finds it by path and refuses.
#[test]
fn a_worktree_git_refuses_to_remove_goes_with_its_folder() {
    let (root, repo) = repo("moved");
    let first = root.join("worktrees/repo/nexus-c");
    dirty_worktree(&repo, &first, "nexus/c");
    let dir = root.join("worktrees/repo/nexus-c-moved");
    std::fs::rename(&first, &dir).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        git(
            &repo,
            &["worktree", "remove", "--force", "--force", &dir.to_string_lossy()]
        )
        .is_err()
    );
    force_drop_worktree(&repo, &dir).unwrap_or_else(|e| panic!("{e}"));
    assert!(!dir.exists());
    project_untouched(&repo);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_project_s_checkout_and_the_folders_around_it_are_never_removed() {
    let (root, repo) = repo("guard");
    for dir in [repo.clone(), root.clone()] {
        assert!(own_linked_worktree(&repo, &dir).is_err(), "{}", dir.display());
        assert!(force_drop_worktree(&repo, &dir).is_err(), "{}", dir.display());
        project_untouched(&repo);
    }
    // Asked from a folder inside the project, the checkout is still found and refused.
    let inside = repo.join("inside");
    std::fs::create_dir_all(&inside).unwrap_or_else(|e| panic!("{e}"));
    assert!(own_linked_worktree(&inside, &repo).is_err());
    project_untouched(&repo);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_folder_that_is_not_one_of_the_repository_s_worktrees_is_never_removed() {
    let (root, repo) = repo("guard-other");
    // A plain folder.
    let plain = root.join("plain");
    std::fs::create_dir_all(&plain).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(plain.join("file.txt"), "mine\n").unwrap_or_else(|e| panic!("{e}"));
    assert!(own_linked_worktree(&repo, &plain).is_err());
    assert!(force_drop_worktree(&repo, &plain).is_err());
    assert!(plain.join("file.txt").exists());
    // Another repository's checkout, and a worktree of it.
    let (other_root, other) = self::repo("guard-another");
    let theirs = other_root.join("worktrees/other/nexus-d");
    dirty_worktree(&other, &theirs, "nexus/d");
    for dir in [&other, &theirs] {
        assert!(own_linked_worktree(&repo, dir).is_err(), "{}", dir.display());
        assert!(force_drop_worktree(&repo, dir).is_err(), "{}", dir.display());
        assert!(dir.join("kept.txt").exists(), "{}", dir.display());
    }
    project_untouched(&repo);
    project_untouched(&other);
    // Its own worktree passes.
    let mine = root.join("worktrees/repo/nexus-e");
    dirty_worktree(&repo, &mine, "nexus/e");
    own_linked_worktree(&repo, &mine).unwrap_or_else(|e| panic!("{e}"));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&other_root);
}
