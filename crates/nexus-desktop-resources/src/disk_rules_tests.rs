use super::*;

const GB: u64 = 1 << 30;
const NOW: i64 = 30 * DAY_MS;

fn row(
    path: &str,
    thread: bool,
    archived: bool,
    can_go: CanGo,
    source: u64,
    output: u64,
    idle_days: i64,
) -> WorktreeRow {
    WorktreeRow {
        listed: Listed {
            path: path.to_string(),
            branch: Some(format!("nexus/{path}")),
            thread_id: thread.then(|| format!("t_{path}")),
            title: None,
            archived,
            updated_at: None,
            live: can_go == CanGo::InUse,
            missing: false,
        },
        size: Some(WorktreeSize {
            build: output,
            dependencies: 0,
            source,
            output: Vec::new(),
        }),
        can_go: Some(can_go),
        output_changed: (output > 0).then_some(NOW - idle_days * DAY_MS),
        review: false,
    }
}

fn rows() -> Vec<WorktreeRow> {
    vec![
        // Running: never suggested, even with old output.
        row("live", true, false, CanGo::InUse, GB, 3 * GB, 9),
        // A stopped session's idle output: cleared, the worktree stays.
        row("idle", true, false, CanGo::Pushed, GB, 4 * GB, 3),
        // Fresh output: not yet.
        row("fresh", true, false, CanGo::Pushed, GB, 2 * GB, 1),
        // Archived and pushed: the whole worktree goes, its output is not counted twice.
        row("arch", true, true, CanGo::Pushed, GB, 2 * GB, 9),
        // Archived with uncommitted files: kept, but its idle output still clears.
        row("dirty", true, true, CanGo::Uncommitted { files: 4 }, GB, GB, 9),
        // No session, merged: goes.
        row("orphan", false, false, CanGo::Merged, GB, 0, 0),
        // No session, unpushed: kept.
        row("unpushed", false, false, CanGo::Unpushed { commits: 2 }, GB, 0, 0),
    ]
}

#[test]
fn suggests_only_what_loses_no_work_and_counts_nothing_twice() {
    let safe = safe_to_free(&rows(), NOW);
    assert_eq!(safe.idle_output.paths, ["idle", "dirty"]);
    assert_eq!(safe.idle_output.bytes, 5 * GB);
    assert_eq!(safe.archived.paths, ["arch"]);
    assert_eq!(safe.archived.bytes, 3 * GB);
    assert_eq!(safe.orphans.paths, ["orphan"]);
    assert_eq!(safe.bytes(), 9 * GB);
    assert_eq!(
        safe.kept,
        Kept {
            uncommitted: 1,
            unpushed: 1,
            in_use: 0
        }
    );
    assert_eq!(
        safe.kept.line().as_deref(),
        Some("Kept: 1 with uncommitted changes, 1 with unpushed commits")
    );
    assert_eq!(Kept::default().line(), None);
}

#[test]
fn a_row_still_measuring_is_neither_counted_nor_suggested() {
    let mut rows = rows();
    for row in &mut rows {
        row.size = None;
    }
    assert!(safe_to_free(&rows, NOW).is_empty());
    assert_eq!(breakdown(&rows, &Folders::default()).total(), 0);
}

#[test]
fn the_bar_splits_worktrees_output_reviews_data_and_cache() {
    let mut rows = rows();
    rows[1].review = true;
    let bar = breakdown(
        &rows,
        &Folders {
            data: Some(2 * GB),
            cache: Some(GB),
            free: Some(100 * GB),
        },
    );
    assert_eq!(bar.reviews, 5 * GB);
    assert_eq!(bar.worktrees, 6 * GB);
    assert_eq!(bar.build_output, 8 * GB);
    assert_eq!(bar.total(), 22 * GB);
    assert_eq!(bar.parts()[4], ("App cache", GB));
}

#[test]
fn sorts_by_size_output_or_name_with_unmeasured_rows_last() {
    let mut rows = rows();
    rows[5].size = None;
    sort_rows(&mut rows, DiskSort::Size);
    let order: Vec<&str> = rows.iter().map(|row| row.listed.path.as_str()).collect();
    assert_eq!(order, ["idle", "live", "arch", "fresh", "dirty", "unpushed", "orphan"]);
    sort_rows(&mut rows, DiskSort::Name);
    assert_eq!(name(&rows[0]), "nexus/arch");
}
