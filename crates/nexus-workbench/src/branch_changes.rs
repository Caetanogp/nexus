//! What a subsession's branch changed against the base it forked from: the files, with the lines each added and
//! removed, and the totals. The core takes them at the end of each of a subsession's turns, right after that turn's
//! checkpoint (`Workbench::checkpoint_after`), and keeps them on its worktree ([`crate::event::Worktree::changes`]),
//! so they survive a restart. Its result frame, `list_sessions` and the desktop's subsession card read them there.
//!
//! What is counted: from where the branch left its base (`git merge-base <base> HEAD`) to the turn's checkpoint, a
//! snapshot of the worktree's files, tracked and untracked but not ignored. So the commits on the branch and the work
//! the agent left uncommitted both count; [`BranchChanges::uncommitted`] says whether any of it was not committed (a
//! merge of the branch alone would leave that part out).
//!
//! Also the child's Tests line ([`tests_line`]). No screen code here.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::git;
use crate::turn_files::{FileStatus, file_stats};

/// The most files [`BranchChanges::files`] keeps; [`BranchChanges::file_count`] still counts them all.
pub const MAX_FILES_KEPT: usize = 200;
/// The most characters a Tests line keeps.
pub const MAX_TESTS_LINE: usize = 300;

/// One file the branch changed. `added` and `removed` are lines; both are 0 for a binary file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    /// Relative to the worktree's top; a rename's new path.
    pub path: String,
    pub added: u32,
    pub removed: u32,
    pub status: FileStatus,
}

impl ChangedFile {
    /// Its status as one letter, as git writes it: `A`, `M`, `D` or `R`.
    pub fn letter(&self) -> char {
        match self.status {
            FileStatus::Added => 'A',
            FileStatus::Modified => 'M',
            FileStatus::Deleted => 'D',
            FileStatus::Renamed => 'R',
        }
    }
}

/// What a session's branch changed against its worktree's base, as one of its turns left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchChanges {
    /// The files, in git's order (by path), at most [`MAX_FILES_KEPT`].
    pub files: Vec<ChangedFile>,
    /// How many files changed in all, past the cap too.
    pub file_count: u32,
    /// Lines added and removed over every file, past the cap too.
    pub added: u32,
    pub removed: u32,
    /// Some of it was not committed when the turn ended: the worktree's files differed from its HEAD.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uncommitted: bool,
    /// The turn end (its `TurnEnd` event's seq in the session's log) they were taken at.
    pub seq: i64,
}

impl BranchChanges {
    /// The totals alone.
    pub fn stat(&self) -> DiffStat {
        DiffStat {
            files: self.file_count,
            added: self.added,
            removed: self.removed,
            uncommitted: self.uncommitted,
        }
    }
}

/// A branch's totals, as `list_sessions` gives them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffStat {
    /// Files changed.
    pub files: u32,
    pub added: u32,
    pub removed: u32,
    /// Some of it was not committed.
    #[serde(default)]
    pub uncommitted: bool,
}

/// What the worktree `dir` changed from where its branch left `base` to `snapshot` (a commit: the turn's checkpoint),
/// taken at turn end `seq`.
pub fn branch_changes(dir: &Path, base: &str, snapshot: &str, seq: i64) -> Result<BranchChanges, String> {
    git::check_ref_arg("base", base)?;
    let head = git::git(dir, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])?;
    let from = git::merge_base(dir, base, &head)?;
    let files = file_stats(dir, &from, snapshot)?;
    let tree = |rev: &str| git::git(dir, &["rev-parse", "--verify", "--quiet", &format!("{rev}^{{tree}}")]);
    let uncommitted = tree(snapshot)? != tree(&head)?;
    Ok(changes_of(files, uncommitted, seq))
}

/// The changes from `files`, with their totals, the list cut at [`MAX_FILES_KEPT`].
pub(crate) fn changes_of(files: Vec<crate::turn_files::TurnFile>, uncommitted: bool, seq: i64) -> BranchChanges {
    let file_count = u32::try_from(files.len()).unwrap_or(u32::MAX);
    let added = files.iter().fold(0u32, |sum, file| sum.saturating_add(file.added));
    let removed = files.iter().fold(0u32, |sum, file| sum.saturating_add(file.removed));
    BranchChanges {
        files: files
            .into_iter()
            .take(MAX_FILES_KEPT)
            .map(|file| ChangedFile {
                path: file.path,
                added: file.added,
                removed: file.removed,
                status: file.status,
            })
            .collect(),
        file_count,
        added,
        removed,
        uncommitted,
        seq,
    }
}

/// The last line of `message` that starts with `Tests:` (after spaces, and a `- ` or `* ` list marker), trimmed and at
/// most [`MAX_TESTS_LINE`] characters. None when no line does.
pub fn tests_line(message: &str) -> Option<String> {
    message.lines().rev().find_map(|line| {
        let line = line.trim();
        let line = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .unwrap_or(line)
            .trim_start();
        line.starts_with("Tests:").then(|| {
            line.chars()
                .take(MAX_TESTS_LINE)
                .collect::<String>()
                .trim_end()
                .to_string()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turn_files::TurnFile;

    fn run(dir: &Path, args: &[&str]) {
        git::git(dir, args).unwrap_or_else(|e| panic!("{e}"));
    }

    #[test]
    fn the_tests_line_is_the_last_line_that_starts_with_tests() {
        assert_eq!(
            tests_line("Done.\nTests: cargo test, 41 passed"),
            Some("Tests: cargo test, 41 passed".into())
        );
        assert_eq!(
            tests_line("Tests: first run failed\nFixed it.\n  - Tests: 50/50 ×20 runs  \nThanks."),
            Some("Tests: 50/50 ×20 runs".into())
        );
        assert_eq!(tests_line("No tests ran. Tests are next."), None);
        assert_eq!(tests_line("Ran the tests: Tests: inline"), None);
        let long = format!("Tests: {}", "é".repeat(400));
        assert_eq!(tests_line(&long).map(|line| line.chars().count()), Some(MAX_TESTS_LINE));
    }

    #[test]
    fn totals_count_every_file_and_the_list_keeps_the_first() {
        let file = |n: usize| TurnFile {
            path: format!("f{n}.rs"),
            added: 2,
            removed: 1,
            status: FileStatus::Modified,
        };
        let changes = changes_of((0..MAX_FILES_KEPT + 5).map(file).collect(), false, 9);
        assert_eq!(changes.files.len(), MAX_FILES_KEPT);
        assert_eq!(changes.file_count as usize, MAX_FILES_KEPT + 5);
        assert_eq!((changes.added, changes.removed), (2 * 205, 205));
        assert_eq!(
            changes.stat(),
            DiffStat {
                files: 205,
                added: 410,
                removed: 205,
                uncommitted: false
            }
        );
    }

    /// A branch with one commit and some work left uncommitted, a new file among it: both count, against where the
    /// branch left its base, not against the base's later commits.
    #[test]
    fn a_branch_counts_its_commits_and_its_uncommitted_work_from_where_it_left_its_base() {
        let dir = std::env::temp_dir().join(format!("nexus-branch-changes-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap_or_else(|e| panic!("{e}"));
        run(&dir, &["init", "-q", "-b", "main"]);
        run(&dir, &["config", "user.email", "t@example.com"]);
        run(&dir, &["config", "user.name", "T"]);
        write("a.rs", "one\ntwo\n");
        run(&dir, &["add", "."]);
        run(&dir, &["commit", "-q", "-m", "base"]);
        run(&dir, &["switch", "-q", "-c", "nexus/work-a1b2"]);
        write("a.rs", "one\n2\nthree\n");
        run(&dir, &["commit", "-q", "-am", "work"]);
        // The base moves on after the branch left it: that is not the branch's change.
        run(&dir, &["switch", "-q", "main"]);
        write("later.rs", "x\n");
        run(&dir, &["add", "."]);
        run(&dir, &["commit", "-q", "-m", "later"]);
        run(&dir, &["switch", "-q", "nexus/work-a1b2"]);

        let snapshot = git::snapshot(&dir).unwrap_or_else(|e| panic!("{e}"));
        let committed = branch_changes(&dir, "main", &snapshot, 7).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            committed.files,
            vec![ChangedFile {
                path: "a.rs".into(),
                added: 2,
                removed: 1,
                status: FileStatus::Modified
            }]
        );
        assert!(!committed.uncommitted && committed.seq == 7);

        write("new.md", "# New\nfile\n");
        let snapshot = git::snapshot(&dir).unwrap_or_else(|e| panic!("{e}"));
        let all = branch_changes(&dir, "main", &snapshot, 9).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((all.file_count, all.added, all.removed), (2, 4, 1));
        assert!(all.uncommitted);
        assert_eq!(all.files[1].letter(), 'A');
        assert!(branch_changes(&dir, "no-such-base", &snapshot, 9).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
