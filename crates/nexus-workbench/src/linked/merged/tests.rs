use super::*;
use crate::event::{ThreadStatus, Worktree};

fn child() -> ThreadSummary {
    let mut summary: ThreadSummary = serde_json::from_value(serde_json::json!({
        "id": "t_child", "projectId": "p", "title": "Rounding fix", "agent": "codex", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": 0, "updatedAt": 0, "archived": false,
        "parentThreadId": "t_parent",
    }))
    .expect("a summary");
    summary.worktree = Some(Worktree {
        path: "/tmp/wt".into(),
        branch: "nexus/rounding-fix".into(),
        base: "main".into(),
        removed: false,
        pull_request: None,
        pull_requests: vec![],
        created_pull_requests: Vec::new(),
        review: None,
        changes: Some(changes(2)),
    });
    summary
}

fn changes(files: u32) -> crate::branch_changes::BranchChanges {
    serde_json::from_value(serde_json::json!({
        "files": [], "fileCount": files, "added": 38, "removed": 12, "seq": 9,
    }))
    .expect("changes")
}

#[test]
fn only_an_idle_subsession_with_its_own_worktree_archives_on_a_merge() {
    assert!(may_archive_merged(&child(), false));
    let mut top = child();
    top.parent_thread_id = None;
    assert!(!may_archive_merged(&top, false), "a session the person started");
    let mut folder = child();
    folder.worktree = None;
    assert!(!may_archive_merged(&folder, false), "no worktree of its own");
    // A merge into the base the parent works on leaves nothing to measure: git, not the measure, tells.
    let mut measured = child();
    if let Some(worktree) = measured.worktree.as_mut() {
        worktree.changes = Some(changes(0));
    }
    assert!(may_archive_merged(&measured, false));
    for status in [ThreadStatus::Starting, ThreadStatus::Running, ThreadStatus::Approval] {
        let mut busy = child();
        busy.status = status;
        assert!(!may_archive_merged(&busy, false), "{status:?}");
    }
    for status in [ThreadStatus::Interrupted, ThreadStatus::Error] {
        let mut ended = child();
        ended.status = status;
        assert!(may_archive_merged(&ended, false), "{status:?}");
    }
    assert!(!may_archive_merged(&child(), true), "its own subsessions still out");
}

#[test]
fn what_the_person_chose_holds() {
    let mut pinned = child();
    pinned.pinned = true;
    assert!(!may_archive_merged(&pinned, false), "pinned");
    let mut kept = child();
    kept.aside.keep_listed = true;
    assert!(!may_archive_merged(&kept, false), "kept in the list");
    let mut restored = child();
    restored.aside.merged_head = Some("a1b2".into());
    assert!(
        !may_archive_merged(&restored, false),
        "restored after a merge archived it"
    );
    let mut archived = child();
    archived.archived = true;
    assert!(!may_archive_merged(&archived, false), "archived already");
    let mut removed = child();
    if let Some(worktree) = removed.worktree.as_mut() {
        worktree.removed = true;
    }
    assert!(!may_archive_merged(&removed, false), "its worktree is gone");
}

fn run(dir: &Path, args: &[&str]) {
    let ok = crate::process::command("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .status()
        .is_ok_and(|status| status.success());
    assert!(ok, "git {args:?}");
}

#[test]
fn a_branch_is_merged_when_the_parents_branch_holds_its_own_commits() {
    let repo = std::env::temp_dir().join(format!("nexus-merged-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&repo).unwrap_or_else(|e| panic!("{e}"));
    run(&repo, &["init", "--quiet", "--initial-branch", "main"]);
    run(&repo, &["commit", "--quiet", "--allow-empty", "-m", "one"]);
    run(&repo, &["branch", "parent"]);
    run(&repo, &["branch", "empty"]);
    run(&repo, &["switch", "--quiet", "-c", "child"]);
    run(&repo, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
    run(&repo, &["switch", "--quiet", "parent"]);
    // A branch with nothing of its own is an ancestor already, with no work to settle.
    let start = git::git(&repo, &["rev-parse", "empty"]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(merged_head(&repo, "empty", "parent"), Ok(Some(start.clone())));
    assert!(!has_own_commits(&repo, "empty", &start));
    assert!(!has_own_commits(&repo, "gone", &start));

    assert_eq!(merged_head(&repo, "child", "parent"), Ok(None), "not merged yet");
    run(&repo, &["merge", "--quiet", "--no-ff", "-m", "merge child", "child"]);
    let head = git::git(&repo, &["rev-parse", "child"]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(merged_head(&repo, "child", "parent"), Ok(Some(head.clone())));
    assert!(has_own_commits(&repo, "child", &head));
    // A fast-forward holds it too.
    run(&repo, &["switch", "--quiet", "main"]);
    run(&repo, &["merge", "--quiet", "--ff-only", "child"]);
    assert_eq!(merged_head(&repo, "child", "main"), Ok(Some(head)));
    // A missing branch: nothing to tell.
    assert_eq!(merged_head(&repo, "gone", "parent"), Ok(None));
    assert_eq!(merged_head(&repo, "child", "gone"), Ok(None));
    assert_eq!(merged_head(&repo, "--all", "parent"), Ok(None));
    let _ = std::fs::remove_dir_all(&repo);
}
