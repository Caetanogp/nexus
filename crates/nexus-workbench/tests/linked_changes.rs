//! What a subsession's branch changed comes back with its result: the branch, the base it was made from, the files
//! with the lines each added and removed, and its Tests line. They are measured at the end of each of its turns, from
//! that turn's checkpoint, and kept on its worktree, so a restart keeps them; `list_sessions` gives the branch and the
//! totals too.

use crate::support;

use std::time::Duration;

use nexus_workbench::event::SessionAgent;
use nexus_workbench::store::Store;
use nexus_workbench::turn_files::FileStatus;
use nexus_workbench::{DiffStat, Limits, Wait, WaitMode};
use support::*;

/// The parent's wait for `child`, answered once it ended.
async fn result_of(s: &Setup, parent: &str, child: &str) -> nexus_workbench::SessionResult {
    let answer = s
        .workbench
        .wait_children(
            parent,
            Wait {
                session_ids: Some(vec![child.to_string()]),
                timeout: Duration::from_secs(60),
                mode: WaitMode::All,
            },
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    answer
        .results
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("no result for {child}"))
}

/// The child writes a file it does not commit (`write`) and ends on a Tests line (`recall` says its whole message
/// back). Its result names its branch and base, counts that file as added and uncommitted, and carries the Tests line;
/// so do its frame and `list_sessions`. The changes are saved on its worktree, where a store opened afresh finds them.
#[tokio::test]
async fn a_result_carries_the_branch_its_changes_and_the_tests_line() {
    let s = setup("changes-result", Limits::default());
    let lead = root_at_work(&s, new_root(&s.project, "relay Plan the release")).await;
    let started = start(
        &s,
        &lead.id,
        SessionAgent::Claude,
        "Totals",
        "write recall Count the totals\nTests: cargo test, 3 passed",
    )
    .await;
    let result = result_of(&s, &lead.id, &started.id).await;
    let child = thread(&s.workbench, &started.id);
    let worktree = child.worktree.clone().unwrap_or_else(|| panic!("no worktree"));
    assert!(
        worktree.branch.starts_with("nexus/write-recall-count-the-totals-"),
        "{}",
        worktree.branch
    );
    assert_eq!(result.branch.as_deref(), Some(worktree.branch.as_str()));
    assert_eq!(result.base.as_deref(), Some("main"));
    assert_eq!(result.tests.as_deref(), Some("Tests: cargo test, 3 passed"));

    let changes = result
        .changes
        .clone()
        .unwrap_or_else(|| panic!("no changes: {result:?}"));
    assert_eq!(changes.file_count, 1, "{changes:?}");
    let file = &changes.files[0];
    assert!(
        file.path.starts_with("msg-") && file.path.ends_with(".txt"),
        "{}",
        file.path
    );
    assert_eq!(file.status, FileStatus::Added);
    assert!(file.added >= 2 && file.removed == 0, "{file:?}");
    assert_eq!((changes.added, changes.removed), (file.added, 0));
    assert!(changes.uncommitted);
    assert_eq!(worktree.changes.as_ref(), Some(&changes));

    let frame = result.frame();
    assert!(
        frame.contains(&format!(
            " branch=\"{}\" base=\"main\" files=\"1\" added=\"{}\" removed=\"0\" uncommitted=\"true\" tests=\"Tests: \
             cargo test, 3 passed\" availability=\"complete\">",
            worktree.branch, file.added
        )),
        "{frame}"
    );
    assert!(
        frame.contains(&format!(
            "\n<nexus-session-files>\nA +{} -0 {}\n</nexus-session-files></nexus-session-result>",
            file.added, file.path
        )),
        "{frame}"
    );

    let listed = s.workbench.list_children(&lead.id).unwrap_or_else(|e| panic!("{e}"));
    let info = &listed.sessions[0];
    assert_eq!(info.branch.as_deref(), Some(worktree.branch.as_str()));
    assert_eq!(info.base.as_deref(), Some("main"));
    assert_eq!(
        info.diff,
        Some(DiffStat {
            files: 1,
            added: file.added,
            removed: 0,
            uncommitted: true
        })
    );
    assert!(info.group_id.is_some() && info.group_id == child.group_id);
    let wire = serde_json::to_value(info).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(wire["branch"], worktree.branch.as_str());
    assert_eq!(wire["diff"]["files"], 1);

    // Saved on the worktree: a store opened afresh, as after a restart, has them.
    let reopened = Store::open(&s.root.join("workbench.sqlite3")).unwrap_or_else(|e| panic!("{e}"));
    let saved = reopened
        .thread(&started.id)
        .unwrap_or_else(|e| panic!("{e}"))
        .and_then(|record| record.summary.worktree)
        .and_then(|worktree| worktree.changes);
    assert_eq!(saved, Some(changes));
    support::cross::done(s).await;
}

/// A child that committed its work and ends on no Tests line: what it committed counts, nothing is uncommitted, and
/// its result has no Tests line. A branch is listed while its result waits.
#[tokio::test]
async fn committed_work_counts_and_no_tests_line_is_none() {
    let s = setup("changes-committed", Limits::default());
    let lead = root_at_work(&s, new_root(&s.project, "relay Plan the release")).await;
    let started = start(&s, &lead.id, SessionAgent::Claude, "Notes", "Count the notes").await;
    // The child's first turn ended: commit a file in its worktree, then message it, so its next turn ends with the
    // commit in its branch.
    let first = result_of(&s, &lead.id, &started.id).await;
    assert_eq!(first.tests, None);
    assert_eq!(first.changes.as_ref().map(|changes| changes.file_count), Some(0));
    assert!(
        first
            .frame()
            .contains(" files=\"0\" added=\"0\" removed=\"0\" availability=\"complete\">"),
        "{}",
        first.frame()
    );
    let worktree = thread(&s.workbench, &started.id)
        .worktree
        .unwrap_or_else(|| panic!("no worktree"));
    let dir = std::path::Path::new(&worktree.path);
    std::fs::write(dir.join("notes.md"), "one\ntwo\nthree\n").unwrap_or_else(|e| panic!("{e}"));
    git(dir, &["add", "notes.md"]);
    git(dir, &["commit", "--quiet", "-m", "notes"]);
    s.workbench
        .message_child(&lead.id, &started.id, "Go on")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let second = result_of(&s, &lead.id, &started.id).await;
    let changes = second.changes.unwrap_or_else(|| panic!("no changes"));
    assert_eq!((changes.file_count, changes.added, changes.removed), (1, 3, 0));
    assert!(!changes.uncommitted);
    assert_eq!(changes.files[0].path, "notes.md");
    assert!(changes.seq > first.seq);
    support::cross::done(s).await;
}
