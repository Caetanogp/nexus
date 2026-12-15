use nexus_resources::disk::WorktreeSize;
use nexus_workbench::cleanup::CanGo;

use super::*;
use crate::disk_rules::safe_to_free;

const GB: u64 = 1 << 30;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const NOW: i64 = 30 * DAY_MS;

fn row(path: &str, thread: bool, archived: bool, can_go: CanGo, source: u64, output: u64) -> WorktreeRow {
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
        output_changed: (output > 0).then_some(NOW - 9 * DAY_MS),
        review: false,
    }
}

fn rows() -> Vec<WorktreeRow> {
    vec![
        row("idle", true, false, CanGo::Pushed, GB, 4 * GB),
        row("arch", true, true, CanGo::Pushed, GB, GB),
        row("dirty", true, true, CanGo::Uncommitted { files: 4 }, GB, 0),
        row("orphan", false, false, CanGo::Merged, 2 * GB, 0),
        row("live", true, false, CanGo::InUse, GB, 0),
    ]
}

#[test]
fn all_suggestions_list_each_line_what_stays_and_the_total() {
    let rows = rows();
    let safe = safe_to_free(&rows, NOW);
    let plan = suggestions(&rows, &safe, None);
    let texts: Vec<&str> = plan.lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Clear build output in 1 worktree",
            "Remove 1 worktree of archived sessions",
            "Remove 1 worktree with no session",
        ]
    );
    assert_eq!(plan.bytes(), 4 * GB + 2 * GB + 2 * GB);
    assert_eq!(plan.title(), "Free 8.0 GB?");
    assert_eq!(plan.button(None), "Free 8.0 GB");
    assert_eq!(plan.button(Some(GB)), "Freeing… 1.0 GB");
    assert_eq!(plan.kept.as_deref(), Some("Kept: 1 with uncommitted changes"));
    assert!(plan.promise().starts_with("Branches stay"));
}

#[test]
fn one_suggestion_runs_only_its_steps() {
    let rows = rows();
    let safe = safe_to_free(&rows, NOW);
    let clear = suggestions(&rows, &safe, Some(Which::IdleOutput));
    assert_eq!(
        clear.steps,
        [Step::Clear {
            path: "idle".into(),
            bytes: 4 * GB
        }]
    );
    assert_eq!(clear.kept, None);
    assert!(clear.promise().starts_with("Each worktree stays"));
    let orphans = suggestions(&rows, &safe, Some(Which::Orphans));
    assert_eq!(orphans.steps.iter().map(Step::path).collect::<Vec<_>>(), ["orphan"]);
}

#[test]
fn free_disk_removes_what_can_go_and_stop_first_frees_a_running_one() {
    let rows = rows();
    let picked: Vec<&WorktreeRow> = rows
        .iter()
        .filter(|row| ["idle", "dirty", "live"].contains(&row.listed.path.as_str()))
        .collect();
    let plain = remove(&picked, &[]);
    assert_eq!(plain.steps.iter().map(Step::path).collect::<Vec<_>>(), ["idle"]);
    assert_eq!(plain.lines[0].text, "Remove 1 worktree");
    assert_eq!(plain.kept.as_deref(), Some("Kept: 2 that would lose work"));
    let live: Vec<&WorktreeRow> = rows.iter().filter(|row| row.listed.path == "live").collect();
    let stop = remove(&live, &["t_live".to_string()]);
    assert_eq!(stop.lines[0].text, "Stop the session and remove its worktree");
    assert!(matches!(&stop.steps[0], Step::Remove { stop: Some(id), .. } if id == "t_live"));
}

#[test]
fn after_freeing_says_what_happened_and_what_is_left() {
    assert_eq!(
        after_line(33 * GB, 0, &SafeToFree::default()),
        "Freed 33.0 GB just now. Nothing else is safe to free."
    );
    let rows = rows();
    let left = safe_to_free(&rows, NOW);
    assert_eq!(
        after_line(GB, 1, &left),
        "Freed 1.0 GB just now. Skipped 1 worktree that changed meanwhile. 8.0 GB more is safe to free."
    );
}
