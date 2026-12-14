//! A subsession archives itself once its parent's branch holds its work (linked/merged.rs): when the parent's turn
//! ends, and on a cleanup sweep. One with nothing of its own, one not merged, one with uncommitted changes, one the
//! person pinned and one the person restored stay.

#![cfg(unix)]

mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nexus_workbench::ThreadPatch;
use nexus_workbench::cleanup::{MergedHead, Rule, Rules};
use nexus_workbench::event::{SessionAgent, ThreadSummary};
use support::*;

fn dir(thread: &ThreadSummary) -> PathBuf {
    PathBuf::from(thread.worktree.as_ref().map(|w| w.path.clone()).unwrap_or_default())
}

fn branch(thread: &ThreadSummary) -> String {
    thread.worktree.as_ref().map(|w| w.branch.clone()).unwrap_or_default()
}

/// A subsession of `parent` whose first turn ended, then a commit on its branch.
async fn child_with_work(s: &Setup, parent: &str, prompt: &str) -> ThreadSummary {
    let made = finished_child(s, parent, child(SessionAgent::Claude, prompt)).await;
    let dir = dir(&made);
    std::fs::write(dir.join(format!("{}.txt", made.id)), "work\n").unwrap_or_else(|e| panic!("{e}"));
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "--quiet", "-m", prompt]);
    made
}

fn merge(repo: &Path, branch: &str) {
    git(
        repo,
        &["merge", "--quiet", "--no-ff", "-m", &format!("Merge {branch}"), branch],
    );
}

fn archived(s: &Setup, id: &str) -> bool {
    support::thread(&s.workbench, id).archived
}

fn none_merged() -> MergedHead {
    Arc::new(|_: &ThreadSummary, _: &Path| None)
}

#[tokio::test]
async fn a_merged_subsession_archives_itself_when_its_parents_turn_ends() {
    let s = setup("merged-subsessions", bounded());
    let repo = s.root.join("repo");
    let lead = root(&s, new_root(&s.project, "Lead")).await;
    let merged = child_with_work(&s, &lead.id, "Rounding fix").await;
    let open = child_with_work(&s, &lead.id, "Tax rules").await;
    let dirty = child_with_work(&s, &lead.id, "Promo audit").await;
    let pinned = child_with_work(&s, &lead.id, "Pinned work").await;
    let empty = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Nothing")).await;
    std::fs::write(dir(&dirty).join("wip.txt"), "wip\n").unwrap_or_else(|e| panic!("{e}"));
    s.workbench
        .update(
            &pinned.id,
            ThreadPatch {
                pinned: Some(true),
                ..ThreadPatch::default()
            },
        )
        .unwrap_or_else(|e| panic!("{e}"));
    // The lead works in the project's folder, on main: the person (or its agent) merges four of them there. The
    // merged branches have no remote: the archived rule still removes the merged one's worktree, since its parent's
    // branch holds its commits.
    for thread in [&merged, &dirty, &pinned, &empty] {
        merge(&repo, &branch(thread));
    }

    // The lead's next turn ends: the merged one goes to the archive.
    s.workbench
        .send(&lead.id, "merged")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    answered(&s.workbench, &lead.id, "merged").await;
    until("the merged subsession is archived", || archived(&s, &merged.id)).await;
    let after = support::thread(&s.workbench, &merged.id);
    assert!(after.aside.merged_head.is_some(), "the merge that archived it is kept");
    until("its agent stopped", || !s.workbench.is_live(&merged.id)).await;
    assert!(
        after.halt.is_none(),
        "archived with no halt: the person can restore and continue it"
    );
    for (thread, why) in [
        (&open, "not merged"),
        (&dirty, "uncommitted changes"),
        (&pinned, "pinned"),
        (&empty, "nothing of its own"),
    ] {
        assert!(!archived(&s, &thread.id), "{why}");
    }

    // Restored by the person: the same merge never archives it again.
    s.workbench
        .update(
            &merged.id,
            ThreadPatch {
                archived: Some(false),
                ..ThreadPatch::default()
            },
        )
        .unwrap_or_else(|e| panic!("{e}"));
    let again = s
        .workbench
        .archive_merged_children(&lead.id)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(again.is_empty(), "{again:?}");
    assert!(!archived(&s, &merged.id));

    // A merge made outside a turn: the cleanup sweep archives it, then its worktree follows the archived rule.
    merge(&repo, &branch(&open));
    let rules = Rules {
        archived: true,
        ..Rules::default()
    };
    let report = s
        .workbench
        .clean_worktrees(&rules, none_merged())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(archived(&s, &open.id));
    let removed: HashMap<&str, Rule> = report
        .removed
        .iter()
        .map(|entry| (entry.thread_id.as_str(), entry.rule))
        .collect();
    assert_eq!(
        removed.get(open.id.as_str()),
        Some(&Rule::Archived),
        "kept: {:?}",
        report.kept
    );
    assert!(!dir(&open).exists());

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
