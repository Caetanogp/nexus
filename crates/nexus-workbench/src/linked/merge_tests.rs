//! The merge on real scratch repositories: a parent's folder on `main`, a subsession's worktree on its own branch.

use super::*;

/// A scratch repository on `main` with one commit, and a worktree beside it on `nexus/attempt-a1b2`, removed when
/// dropped.
struct Repos {
    root: PathBuf,
}

impl Repos {
    fn new(name: &str) -> Repos {
        let root = std::env::temp_dir().join(format!("nexus-merge-{name}-{}", uuid::Uuid::new_v4().simple()));
        let repos = Repos { root };
        std::fs::create_dir_all(repos.parent()).unwrap_or_else(|e| panic!("{e}"));
        let parent = repos.parent();
        run(&parent, &["init", "-q", "-b", "main"]);
        run(&parent, &["config", "user.name", "T"]);
        run(&parent, &["config", "user.email", "t@example.com"]);
        run(&parent, &["config", "commit.gpgsign", "false"]);
        write(&parent, "a.rs", "one\ntwo\nthree\n");
        run(&parent, &["add", "."]);
        run(&parent, &["commit", "-q", "-m", "base"]);
        let child = repos.child();
        run(
            &parent,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                BRANCH,
                child.to_str().unwrap_or_default(),
                "main",
            ],
        );
        repos
    }

    fn parent(&self) -> PathBuf {
        self.root.join("parent")
    }

    fn child(&self) -> PathBuf {
        self.root.join("child")
    }

    fn target(&self) -> Target {
        Target {
            dir: self.parent(),
            branch: BRANCH.into(),
            child_dir: Some(self.child()),
            title: "Fix the totals".into(),
        }
    }
}

impl Drop for Repos {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.root) {
            eprintln!("{error}");
        }
    }
}

const BRANCH: &str = "nexus/attempt-a1b2";

fn run(dir: &Path, args: &[&str]) -> String {
    git::git(dir, args).unwrap_or_else(|e| panic!("git {args:?}: {e}"))
}

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap_or_else(|e| panic!("{e}"));
}

fn commit(dir: &Path, name: &str, text: &str, message: &str) {
    write(dir, name, text);
    run(dir, &["add", "."]);
    run(dir, &["commit", "-q", "-m", message]);
}

#[test]
fn a_clean_branch_merges_with_a_commit_that_names_the_subsession() {
    let repos = Repos::new("clean");
    commit(&repos.child(), "b.rs", "new\n", "add b");
    let outcome = merge_into(&repos.target()).unwrap_or_else(|e| panic!("{e}"));
    let MergeOutcome::Merged { branch, into, commit } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!((branch.as_str(), into.as_str()), (BRANCH, "main"));
    assert_eq!(run(&repos.parent(), &["rev-parse", "HEAD"]), commit);
    assert_eq!(
        run(&repos.parent(), &["log", "-1", "--format=%s"]),
        "Merge subsession \"Fix the totals\" (nexus/attempt-a1b2)"
    );
    assert_eq!(
        run(&repos.parent(), &["rev-list", "--parents", "-1", "HEAD"])
            .split(' ')
            .count(),
        3
    );
    assert!(repos.parent().join("b.rs").exists());
    // Merged again: nothing left to merge.
    assert!(matches!(merge_into(&repos.target()), Ok(MergeOutcome::UpToDate { .. })));
}

#[test]
fn a_conflict_is_aborted_and_names_its_paths() {
    let repos = Repos::new("conflict");
    commit(&repos.child(), "a.rs", "one\nTWO\nthree\n", "child edit");
    commit(&repos.parent(), "a.rs", "one\n2\nthree\n", "parent edit");
    let head = run(&repos.parent(), &["rev-parse", "HEAD"]);
    let outcome = merge_into(&repos.target()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        outcome,
        MergeOutcome::Conflict {
            branch: BRANCH.into(),
            into: "main".into(),
            paths: vec!["a.rs".into()],
        }
    );
    // Never left mid-merge: same commit, no MERGE_HEAD, nothing uncommitted.
    assert!(!merging(&repos.parent()));
    assert_eq!(run(&repos.parent(), &["rev-parse", "HEAD"]), head);
    assert_eq!(run(&repos.parent(), &["status", "--porcelain"]), "");
}

#[test]
fn uncommitted_work_on_either_side_refuses_before_git_merges() {
    let repos = Repos::new("dirty");
    commit(&repos.child(), "b.rs", "new\n", "add b");
    // The child left a file it did not commit.
    write(&repos.child(), "c.rs", "left\n");
    let refused = merge_into(&repos.target()).err().unwrap_or_default();
    assert!(refused.contains("did not commit (1 file)"), "{refused}");
    std::fs::remove_file(repos.child().join("c.rs")).unwrap_or_else(|e| panic!("{e}"));
    // The parent's folder has a tracked change.
    write(&repos.parent(), "a.rs", "changed\n");
    let refused = merge_into(&repos.target()).err().unwrap_or_default();
    assert!(refused.contains("uncommitted changes in 1 file"), "{refused}");
    assert_eq!(run(&repos.parent(), &["log", "-1", "--format=%s"]), "base");
    // An untracked file the merge does not touch does not refuse it.
    run(&repos.parent(), &["checkout", "--", "a.rs"]);
    write(&repos.parent(), "scratch.txt", "mine\n");
    assert!(matches!(merge_into(&repos.target()), Ok(MergeOutcome::Merged { .. })));
}

#[test]
fn an_untracked_file_the_merge_would_overwrite_refuses_and_changes_nothing() {
    let repos = Repos::new("untracked");
    commit(&repos.child(), "b.rs", "theirs\n", "add b");
    write(&repos.parent(), "b.rs", "mine\n");
    let refused = merge_into(&repos.target()).err().unwrap_or_default();
    assert!(refused.starts_with("git refused the merge"), "{refused}");
    assert!(!merging(&repos.parent()));
    assert_eq!(
        std::fs::read_to_string(repos.parent().join("b.rs")).unwrap_or_default(),
        "mine\n"
    );
    assert_eq!(run(&repos.parent(), &["log", "-1", "--format=%s"]), "base");
}

#[test]
fn a_detached_head_a_merge_under_way_or_a_missing_branch_refuses() {
    let repos = Repos::new("refusals");
    commit(&repos.child(), "b.rs", "new\n", "add b");
    let gone = Target {
        branch: "nexus/gone-0000".into(),
        child_dir: None,
        ..repos.target()
    };
    assert_eq!(
        merge_into(&gone).err().as_deref(),
        Some("The branch nexus/gone-0000 is gone.")
    );
    let bad = Target {
        branch: "-x".into(),
        ..repos.target()
    };
    assert!(merge_into(&bad).is_err());
    run(&repos.parent(), &["checkout", "-q", "--detach"]);
    let refused = merge_into(&repos.target()).err().unwrap_or_default();
    assert!(refused.contains("detached HEAD"), "{refused}");
}

fn summary(id: &str, parent: Option<&str>, group: Option<&str>, archived: bool) -> ThreadSummary {
    serde_json::from_value(
        serde_json::json!({"id":id,"projectId":"p","title":id,"agent":"claude","model":null,
        "permissionMode":"default","via":"nexus","status":"idle","costUsd":0.0,"nexusSessions":[],
        "contextTokens":null,"contextWindow":null,"createdAt":1,"updatedAt":2,"archived":archived,
        "parentThreadId":parent,"groupId":group}),
    )
    .unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn siblings_share_the_parent_the_group_and_the_task_and_are_not_archived() {
    let kept = summary("a", Some("lead"), Some("turn-1"), false);
    let threads = [
        kept.clone(),
        summary("b", Some("lead"), Some("turn-1"), false),
        summary("c", Some("lead"), Some("turn-1"), true),
        summary("d", Some("lead"), Some("turn-2"), false),
        summary("e", Some("other"), Some("turn-1"), false),
        summary("g", Some("lead"), Some("turn-1"), false),
        summary("lead", None, None, false),
    ];
    // "g" came from the same turn on another task: not an attempt at "a"'s.
    let task = |id: &str| Some(String::from(if id == "g" { "Write the changelog" } else { "Fix it" }));
    assert_eq!(siblings(&threads, &kept, task), vec!["b".to_string()]);
    let alone = summary("f", Some("lead"), None, false);
    assert!(siblings(&threads, &alone, task).is_empty());
    // No task known (its first message isn't logged yet): no sibling is sure, so none.
    assert!(siblings(&threads, &kept, |_| None).is_empty());
}
