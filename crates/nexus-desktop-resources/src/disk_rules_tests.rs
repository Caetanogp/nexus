use super::*;
use crate::status::{LoadStatus, TabCount};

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
fn a_row_not_yet_measured_or_checked_holds_free_back() {
    let mut rows = rows();
    assert!(safe_to_free(&rows, NOW).ready());
    assert_eq!(safe_to_free(&rows, NOW).pending_line(), None);
    rows[0].size = None;
    rows[3].can_go = None;
    let safe = safe_to_free(&rows, NOW);
    assert_eq!(safe.pending, 2);
    assert!(!safe.ready());
    // What was found so far still shows.
    assert_eq!(safe.orphans.paths, ["orphan"]);
    assert_eq!(
        safe.pending_line().as_deref(),
        Some("Checking 2 more worktrees. Free waits until every check ends.")
    );
}

fn progress(phase: ScanPhase, listed: usize, measured: usize, sized: usize) -> ScanProgress {
    ScanProgress {
        listed_once: phase != ScanPhase::Listing,
        phase,
        listed,
        measured,
        checked: measured,
        sized,
        fresh: false,
    }
}

#[test]
fn the_count_is_a_ring_until_the_total_stops_growing() {
    let listing = progress(ScanPhase::Listing, 0, 0, 0);
    assert_eq!(tab_count(&listing, 0), TabCount::Hidden);
    let measuring = progress(ScanPhase::Measuring, 4, 1, 1);
    assert_eq!(tab_count(&measuring, 5 * GB), TabCount::Progress(Some(0.25)));
    let fresh = ScanProgress {
        fresh: true,
        ..progress(ScanPhase::Measuring, 4, 4, 4)
    };
    assert_eq!(tab_count(&fresh, 5 * GB), TabCount::Text("5.0 GB".into()));
    let done = progress(ScanPhase::Finished(Instant::now()), 4, 4, 4);
    assert_eq!(tab_count(&done, 5 * GB), TabCount::Text("5.0 GB".into()));
    // Listing again over rows on the page: an empty ring, not a number that may change.
    let again = ScanProgress {
        listed_once: true,
        ..listing
    };
    assert_eq!(tab_count(&again, 5 * GB), TabCount::Progress(None));
}

#[test]
fn the_status_says_what_the_scan_is_doing() {
    let now = Instant::now();
    let text = |status: LoadStatus| match status {
        LoadStatus::Working { text, progress } => (text.to_string(), progress, None),
        LoadStatus::Done { text, action } => (text.to_string(), None, action.map(|(label, _)| label.to_string())),
        LoadStatus::Problem { text, action } => (
            format!("problem: {text}"),
            None,
            action.map(|(label, _)| label.to_string()),
        ),
    };
    assert_eq!(
        text(load_status(&progress(ScanPhase::Listing, 0, 0, 0), now)),
        ("Listing worktrees…".into(), None, None)
    );
    assert_eq!(
        text(load_status(&progress(ScanPhase::Measuring, 4, 1, 1), now)),
        ("Measuring 1 of 4 worktrees…".into(), Some(0.25), None)
    );
    // Opened over a stale cache: every row shows its old size while it is measured again.
    assert_eq!(
        text(load_status(&progress(ScanPhase::Measuring, 4, 1, 4), now)),
        ("Updating 3 worktrees…".into(), Some(0.25), None)
    );
    let six = now - std::time::Duration::from_secs(6 * 60);
    assert_eq!(
        text(load_status(&progress(ScanPhase::Finished(six), 4, 4, 4), now)),
        ("Measured 6 min ago".into(), None, Some("Measure again".into()))
    );
    assert_eq!(
        text(load_status(&progress(ScanPhase::Failed, 0, 0, 0), now)),
        (
            "problem: Couldn't list worktrees".into(),
            None,
            Some("Try again".into())
        )
    );
}

#[test]
fn the_order_taken_at_the_start_keeps_unmeasured_rows_in_name_order() {
    let mut rows = rows();
    for row in &mut rows[..4] {
        row.size = None;
    }
    // Measured rows by size, then the rest by name.
    let names: Vec<&str> = order(&rows, DiskSort::Size)
        .into_iter()
        .map(|ix| rows[ix].listed.path.as_str())
        .collect();
    assert_eq!(names, ["dirty", "orphan", "unpushed", "arch", "fresh", "idle", "live"]);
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

#[test]
fn last_active_sorts_newest_first_with_unknown_times_last() {
    let mut rows = rows();
    rows[0].listed.updated_at = Some(10);
    rows[3].listed.updated_at = Some(30);
    rows[6].listed.updated_at = Some(20);
    sort_rows(&mut rows, DiskSort::LastActive);
    let order: Vec<&str> = rows.iter().map(|row| row.listed.path.as_str()).collect();
    // Then the rows with no time, by name.
    assert_eq!(order, ["arch", "unpushed", "live", "dirty", "fresh", "idle", "orphan"]);
    assert_eq!(DiskSort::LastActive.label(), "Last active");
}

#[test]
fn filters_keep_what_can_go_what_stays_and_orphans() {
    let mut rows = rows();
    // A row still being checked: only All keeps it.
    rows[1].can_go = None;
    let paths = |filter: DiskFilter| -> Vec<&str> {
        rows.iter()
            .filter(|row| filter.keeps(row))
            .map(|row| row.listed.path.as_str())
            .collect()
    };
    assert_eq!(paths(DiskFilter::All).len(), 7);
    assert_eq!(paths(DiskFilter::CanGo), ["fresh", "arch", "orphan"]);
    assert_eq!(paths(DiskFilter::Kept), ["live", "dirty", "unpushed"]);
    assert_eq!(paths(DiskFilter::NoSession), ["orphan", "unpushed"]);
    assert_eq!(filter_counts(&rows), [7, 3, 3, 2]);
}

#[test]
fn find_matches_name_branch_folder_and_session_title_in_any_case() {
    let mut row = rows().remove(0);
    row.listed.path = "/home/me/nexus-worktrees/nexus/k3f9".into();
    row.listed.branch = Some("nexus/k3f9".into());
    assert!(matches(&row, None, ""));
    assert!(matches(&row, None, "k3f9"));
    assert!(matches(&row, None, "nexus-worktrees"));
    assert!(matches(&row, Some("Session Start Timing"), "start timing"));
    assert!(!matches(&row, Some("Session start timing"), "bots"));
    // The listed title counts when the session is not loaded.
    row.listed.title = Some("Bots contract gaps".into());
    assert!(matches(&row, None, "bots"));
}
