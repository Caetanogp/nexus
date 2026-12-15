//! The Disk tab and the free-disk confirmation over a fake host (boards D1–D3, and "Free disk" on S1).

use gpui_kit::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext};
use nexus_resources::disk::WorktreeSize;
use nexus_workbench::cleanup::{CanGo, Listed};

use crate::disk_rules::{Folders, WorktreeRow};
use crate::page::{ResourcesPage, Tab};
use crate::page_tests::open;
use crate::test_host::{FakeHost, session};

const GB: u64 = 1 << 30;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn worktree(path: &str, thread: Option<&str>, archived: bool, can_go: CanGo, output: u64) -> WorktreeRow {
    WorktreeRow {
        listed: Listed {
            path: path.into(),
            branch: Some(format!("nexus/{path}")),
            thread_id: thread.map(str::to_string),
            title: None,
            archived,
            updated_at: None,
            live: can_go == CanGo::InUse,
            missing: false,
        },
        size: Some(WorktreeSize {
            build: output,
            dependencies: 0,
            source: GB,
            output: Vec::new(),
        }),
        can_go: Some(can_go),
        output_changed: (output > 0).then(|| crate::disk_tab::now_ms() - 9 * DAY_MS),
        review: false,
    }
}

fn set_rows(page: &Entity<ResourcesPage>, rows: Vec<WorktreeRow>, cx: &mut VisualTestContext) {
    page.update(cx, |page, cx| {
        page.disk.update(cx, |disk, _| {
            disk.set(
                rows,
                Folders {
                    data: Some(GB),
                    cache: Some(GB),
                    free: Some(100 * GB),
                },
            )
        });
        cx.notify();
    });
    cx.run_until_parked();
}

fn focus(page: &Entity<ResourcesPage>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let focus = page.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
}

#[gpui_kit::test]
fn the_tab_shows_the_breakdown_suggestions_and_each_worktree(cx: &mut TestAppContext) {
    let (page, mut cx) = open(FakeHost::with(vec![]), Tab::Disk, cx);
    set_rows(
        &page,
        vec![
            worktree("/w/idle", Some("t_idle"), false, CanGo::Pushed, 4 * GB),
            worktree("/w/arch", Some("t_arch"), true, CanGo::Pushed, 0),
            worktree("/w/dirty", Some("t_dirty"), true, CanGo::Uncommitted { files: 4 }, 0),
        ],
        &mut cx,
    );
    for selector in [
        "resources-disk-breakdown",
        "resources-free-all",
        "resources-suggest-idleoutput",
        "resources-suggest-archived",
        "resources-wt-/w/dirty",
        "resources-wt-check-/w/arch",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} is drawn");
    }
    assert!(
        cx.debug_bounds("resources-suggest-orphans").is_none(),
        "an empty suggestion hides"
    );
    assert!(
        cx.debug_bounds("resources-wt-check-/w/dirty").is_none(),
        "a worktree that would lose work has no checkbox"
    );
}

#[gpui_kit::test]
fn free_all_asks_then_runs_each_step_and_says_what_it_freed(cx: &mut TestAppContext) {
    let host = FakeHost::with(vec![]);
    let (page, mut cx) = open(host.clone(), Tab::Disk, cx);
    set_rows(
        &page,
        vec![
            worktree("/w/idle", Some("t_idle"), false, CanGo::Pushed, 4 * GB),
            worktree("/w/arch", Some("t_arch"), true, CanGo::Pushed, 0),
        ],
        &mut cx,
    );
    click(&mut cx, "resources-free-all");
    assert!(cx.debug_bounds("resources-free-dialog").is_some());
    assert!(host.asked().is_empty(), "nothing runs before the confirmation");
    focus(&page, &mut cx);
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("resources-free-dialog").is_none(), "Esc cancels");
    click(&mut cx, "resources-free-all");
    focus(&page, &mut cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        host.asked(),
        vec!["clear /w/idle".to_string(), "remove /w/arch".to_string()]
    );
    page.read_with(&cx, |page, _| {
        assert!(page.freeing.is_none());
        // The fake host's clear frees nothing; the removed worktree held 1 GB.
        assert_eq!(page.freed.map(|freed| (freed.bytes, freed.skipped)), Some((GB, 0)));
    });
}

#[gpui_kit::test]
fn a_stopped_session_frees_its_disk_after_asking(cx: &mut TestAppContext) {
    let host = FakeHost::with(vec![session("t_b", false, false, true)]);
    let (page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    set_rows(
        &page,
        vec![worktree("/w/b", Some("t_b"), false, CanGo::Pushed, 0)],
        &mut cx,
    );
    click(&mut cx, "resources-free-t_b");
    click(&mut cx, "resources-free-confirm");
    assert_eq!(host.asked(), vec!["remove /w/b".to_string()]);
}
