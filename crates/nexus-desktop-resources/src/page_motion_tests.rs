//! Rows that leave the page's lists (boards X1 and D3): they stay drawn where they were while they fade and fold, then
//! go. Less motion takes them away at once. Bar segments are keyed by what they show.

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use nexus_resources::disk::WorktreeSize;
use nexus_workbench::cleanup::{CanGo, Listed};

use crate::disk_rules::{Folders, WorktreeRow};
use crate::leaving::leave_time;
use crate::page::{ResourcesPage, Tab};
use crate::page_tests::open;
use crate::test_host::{FakeHost, session};

const GB: u64 = 1 << 30;

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn worktree(path: &str) -> WorktreeRow {
    WorktreeRow {
        listed: Listed {
            path: path.into(),
            branch: Some(format!("nexus/{path}")),
            thread_id: None,
            title: None,
            archived: false,
            updated_at: None,
            live: false,
            missing: false,
        },
        size: Some(WorktreeSize {
            build: 0,
            dependencies: 0,
            source: GB,
            output: Vec::new(),
        }),
        can_go: Some(CanGo::Pushed),
        output_changed: None,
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

/// Session `b` stops holding anything: the host no longer lists it.
fn drop_b(host: &FakeHost, page: &Entity<ResourcesPage>, cx: &mut VisualTestContext) {
    host.sessions.borrow_mut().retain(|row| row.id != "b");
    page.update(cx, |page, cx| {
        page.refresh_sessions(cx);
        cx.notify();
    });
    cx.run_until_parked();
}

fn host() -> std::rc::Rc<FakeHost> {
    FakeHost::with(vec![session("a", true, true, true), session("b", false, true, true)])
}

#[gpui_kit::test]
fn a_session_that_leaves_fades_and_folds_where_it_was(cx: &mut TestAppContext) {
    let host = host();
    let (page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    assert!(drawn(&mut cx, "resources-session-b"));
    drop_b(&host, &page, &mut cx);
    assert!(!drawn(&mut cx, "resources-session-b"));
    assert!(
        drawn(&mut cx, "resources-session-leaving-b"),
        "it fades and folds first"
    );
    cx.executor().advance_clock(leave_time());
    cx.run_until_parked();
    assert!(!drawn(&mut cx, "resources-session-leaving-b"), "then it is gone");
    assert!(drawn(&mut cx, "resources-session-a"));
}

#[gpui_kit::test]
fn less_motion_lets_a_session_go_at_once(cx: &mut TestAppContext) {
    let host = host();
    let (page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    drop_b(&host, &page, &mut cx);
    assert!(!drawn(&mut cx, "resources-session-b"));
    assert!(!drawn(&mut cx, "resources-session-leaving-b"));
}

#[gpui_kit::test]
fn a_removed_worktree_fades_and_folds_and_the_bar_keeps_its_parts(cx: &mut TestAppContext) {
    let (page, mut cx) = open(FakeHost::with(vec![]), Tab::Disk, cx);
    set_rows(&page, vec![worktree("/w/a"), worktree("/w/b")], &mut cx);
    assert!(drawn(&mut cx, "resources-disk-part-Worktrees"));
    set_rows(&page, vec![worktree("/w/a")], &mut cx);
    assert!(!drawn(&mut cx, "resources-wt-/w/b"));
    assert!(drawn(&mut cx, "resources-wt-leaving-/w/b"));
    assert!(
        drawn(&mut cx, "resources-disk-part-Worktrees"),
        "the segment resizes in place"
    );
    cx.executor().advance_clock(leave_time());
    cx.run_until_parked();
    assert!(!drawn(&mut cx, "resources-wt-leaving-/w/b"));
    assert!(drawn(&mut cx, "resources-wt-/w/a"));
}
