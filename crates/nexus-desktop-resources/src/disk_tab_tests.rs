//! The Disk tab and the free-disk confirmation over a fake host (boards D1–D3, and "Free disk" on S1).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{
    App, Context, Entity, Focusable as _, Modifiers, Subscription, TestAppContext, VisualTestContext, Window,
};
use nexus_resources::disk::WorktreeSize;
use nexus_workbench::cleanup::{CanGo, Listed};
use nexus_workbench::idle_hold::Hold;

use crate::disk_rules::{Folders, WorktreeRow};
use crate::disk_scan::Roots;
use crate::host::{Reply, ResourcesHost, SessionRow};
use crate::page::{ResourcesPage, Tab};
use crate::page_tests::open;
use crate::status::{LoadStatus, StatusAction, TabCount};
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
    // Board F4: the button became the progress bar, each line is checked, and "Done" holds.
    for selector in [
        "resources-free-progress",
        "resources-free-line-0-done",
        "resources-free-line-1-done",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} is drawn");
    }
    assert!(cx.debug_bounds("resources-free-confirm").is_none());
    assert!(
        cx.debug_bounds("resources-free-cancel").is_none(),
        "nothing to cancel once it runs"
    );
    page.read_with(&cx, |page, _| {
        let freeing = page.freeing.as_ref().expect("the dialog holds");
        assert!(freeing.done);
        assert_eq!(freeing.plan.title(freeing.freed, freeing.done), "Freed 1.0 GB");
    });
    cx.executor()
        .advance_clock(nexus_desktop_ui::motion::SLOW + nexus_desktop_ui::motion::UI_EXIT);
    cx.run_until_parked();
    assert!(cx.debug_bounds("resources-free-dialog").is_none(), "then it closes");
    page.read_with(&cx, |page, _| {
        assert!(page.freeing.is_none());
        // The fake host's clear frees nothing; the removed worktree held 1 GB.
        assert_eq!(page.freed.map(|freed| (freed.bytes, freed.skipped)), Some((GB, 0)));
    });
}

#[gpui_kit::test]
fn under_less_motion_the_run_ends_with_no_fade(cx: &mut TestAppContext) {
    let host = FakeHost::with(vec![]);
    let (page, mut cx) = open(host.clone(), Tab::Disk, cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    set_rows(
        &page,
        vec![worktree("/w/arch", Some("t_arch"), true, CanGo::Pushed, 0)],
        &mut cx,
    );
    click(&mut cx, "resources-free-all");
    click(&mut cx, "resources-free-confirm");
    assert!(cx.debug_bounds("resources-free-line-0-done").is_some());
    cx.executor().advance_clock(nexus_desktop_ui::motion::SLOW);
    cx.run_until_parked();
    page.read_with(&cx, |page, _| {
        assert!(page.freeing.is_none(), "it closes right after the hold");
        assert_eq!(page.freed.map(|freed| freed.bytes), Some(GB));
    });
}

fn unmeasured(mut row: WorktreeRow) -> WorktreeRow {
    row.size = None;
    row.can_go = None;
    row.output_changed = None;
    row
}

fn size(source: u64) -> (WorktreeSize, Option<i64>) {
    (
        WorktreeSize {
            build: 0,
            dependencies: 0,
            source,
            output: Vec::new(),
        },
        None,
    )
}

fn land(page: &Entity<ResourcesPage>, path: &str, source: u64, cx: &mut VisualTestContext) {
    page.update(cx, |page, cx| {
        page.disk.update(cx, |disk, cx| {
            disk.land(path, size(source), CanGo::Pushed);
            cx.notify();
        })
    });
    cx.run_until_parked();
}

fn finish(page: &Entity<ResourcesPage>, cx: &mut VisualTestContext) {
    page.update(cx, |page, cx| {
        page.disk.update(cx, |disk, cx| {
            disk.finish(std::time::Instant::now());
            cx.notify();
        })
    });
    cx.run_until_parked();
}

fn count(page: &Entity<ResourcesPage>, cx: &VisualTestContext) -> TabCount {
    page.read_with(cx, |page, cx| page.disk_count(cx))
}

fn status(page: &Entity<ResourcesPage>, cx: &VisualTestContext) -> Option<LoadStatus> {
    page.read_with(cx, |page, cx| page.disk_status(cx))
}

fn top(cx: &mut VisualTestContext, selector: &'static str) -> gpui_kit::Pixels {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .origin
        .y
}

#[gpui_kit::test]
fn while_measuring_the_tab_shows_progress_not_a_growing_total(cx: &mut TestAppContext) {
    let (page, mut cx) = open(FakeHost::with(vec![]), Tab::Disk, cx);
    set_rows(
        &page,
        vec![
            worktree("/w/a", Some("t_a"), false, CanGo::Pushed, 0),
            unmeasured(worktree("/w/b", Some("t_b"), false, CanGo::Pushed, 0)),
        ],
        &mut cx,
    );
    assert_eq!(count(&page, &cx), TabCount::Progress(Some(0.5)));
    assert_eq!(
        status(&page, &cx),
        Some(LoadStatus::Working {
            text: "Measuring 1 of 2 worktrees…".into(),
            progress: Some(0.5)
        })
    );
    for selector in [
        "resources-disk-part-unmeasured",
        "resources-disk-legend-unmeasured",
        "resources-status",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} is drawn");
    }
    land(&page, "/w/b", GB, &mut cx);
    finish(&page, &mut cx);
    // Two worktrees of 1 GB, and 1 GB each of data and cache.
    assert_eq!(count(&page, &cx), TabCount::Text("4.0 GB".into()));
    assert!(matches!(
        status(&page, &cx),
        Some(LoadStatus::Done { ref text, action: Some((_, StatusAction::MeasureDiskAgain)) }) if text == "Measured just now"
    ));
    assert!(cx.debug_bounds("resources-disk-legend-unmeasured").is_none());
}

#[gpui_kit::test]
fn opened_over_a_stale_cache_the_old_numbers_stay_while_they_update(cx: &mut TestAppContext) {
    let (page, mut cx) = open(FakeHost::with(vec![]), Tab::Disk, cx);
    set_rows(
        &page,
        vec![
            worktree("/w/a", Some("t_a"), false, CanGo::Pushed, 0),
            worktree("/w/b", Some("t_b"), false, CanGo::Pushed, 0),
        ],
        &mut cx,
    );
    page.update(&mut cx, |page, cx| {
        page.disk.update(cx, |disk, cx| {
            disk.set_stale(&["/w/a", "/w/b"]);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(matches!(
        status(&page, &cx),
        Some(LoadStatus::Working { ref text, .. }) if text == "Updating 2 worktrees…"
    ));
    assert!(
        cx.debug_bounds("resources-disk-legend-unmeasured").is_none(),
        "no placeholders over numbers already known"
    );
}

#[gpui_kit::test]
fn free_waits_until_every_row_is_checked(cx: &mut TestAppContext) {
    let host = FakeHost::with(vec![]);
    let (page, mut cx) = open(host.clone(), Tab::Disk, cx);
    set_rows(
        &page,
        vec![
            worktree("/w/arch", Some("t_arch"), true, CanGo::Pushed, 0),
            unmeasured(worktree("/w/new", Some("t_new"), false, CanGo::Pushed, 0)),
        ],
        &mut cx,
    );
    assert!(
        cx.debug_bounds("resources-suggest-archived").is_some(),
        "what was found so far shows"
    );
    assert!(cx.debug_bounds("resources-free-pending").is_some());
    assert!(cx.debug_bounds("resources-free-none").is_none());
    click(&mut cx, "resources-free-all");
    click(&mut cx, "resources-suggest-archived-go");
    assert!(
        cx.debug_bounds("resources-free-dialog").is_none(),
        "nothing frees while a check runs"
    );
    land(&page, "/w/new", GB, &mut cx);
    assert!(cx.debug_bounds("resources-free-pending").is_none());
    click(&mut cx, "resources-free-all");
    assert!(cx.debug_bounds("resources-free-dialog").is_some());
}

#[gpui_kit::test]
fn the_order_holds_while_measuring_and_sorts_once_at_the_end(cx: &mut TestAppContext) {
    let (page, mut cx) = open(FakeHost::with(vec![]), Tab::Disk, cx);
    set_rows(
        &page,
        vec![
            unmeasured(worktree("/w/a", Some("t_a"), false, CanGo::Pushed, 0)),
            unmeasured(worktree("/w/b", Some("t_b"), false, CanGo::Pushed, 0)),
        ],
        &mut cx,
    );
    assert!(top(&mut cx, "resources-wt-/w/a") < top(&mut cx, "resources-wt-/w/b"));
    land(&page, "/w/b", 10 * GB, &mut cx);
    assert!(
        top(&mut cx, "resources-wt-/w/a") < top(&mut cx, "resources-wt-/w/b"),
        "a measured row does not jump under the cursor"
    );
    land(&page, "/w/a", GB, &mut cx);
    finish(&page, &mut cx);
    assert!(
        top(&mut cx, "resources-wt-/w/b") < top(&mut cx, "resources-wt-/w/a"),
        "the largest first once the scan ends"
    );
}

/// A host whose worktree list fails until told otherwise.
struct Flaky {
    fake: Rc<FakeHost>,
    fail: Cell<bool>,
}

impl ResourcesHost for Flaky {
    fn sessions(&self, cx: &App) -> Vec<SessionRow> {
        self.fake.sessions(cx)
    }
    fn sessions_loaded(&self, cx: &App) -> bool {
        self.fake.sessions_loaded(cx)
    }
    fn observe_sessions(&self, cx: &mut Context<ResourcesPage>) -> Subscription {
        self.fake.observe_sessions(cx)
    }
    fn roots(&self, cx: &App) -> Roots {
        self.fake.roots(cx)
    }
    fn worktrees(&self, cx: &App) -> Reply<Vec<Listed>> {
        if self.fail.get() {
            let (send, receive) = futures::channel::oneshot::channel();
            let _ = send.send(Err("git failed".to_string()));
            return receive;
        }
        self.fake.worktrees(cx)
    }
    fn idle_holds(&self, cx: &App) -> Reply<HashMap<String, Hold>> {
        self.fake.idle_holds(cx)
    }
    fn stop(&self, id: &str, cx: &mut App) {
        self.fake.stop(id, cx)
    }
    fn archive(&self, id: &str, window: &mut Window, cx: &mut App) {
        self.fake.archive(id, window, cx)
    }
    fn remove_worktree(&self, listed: Listed, cx: &mut App) -> Reply<()> {
        self.fake.remove_worktree(listed, cx)
    }
    fn clear_output(&self, path: String, cx: &mut App) -> Reply<u64> {
        self.fake.clear_output(path, cx)
    }
    fn stop_process(&self, id: String, pid: u32, cx: &mut App) -> Reply<()> {
        self.fake.stop_process(id, pid, cx)
    }
    fn open_session(&self, id: &str, window: &mut Window, cx: &mut App) {
        self.fake.open_session(id, window, cx)
    }
    fn show_in_files(&self, path: &str, cx: &mut App) {
        self.fake.show_in_files(path, cx)
    }
    fn open_worktree_settings(&self, window: &mut Window, cx: &mut App) {
        self.fake.open_worktree_settings(window, cx)
    }
    fn close(&self, window: &mut Window, cx: &mut App) {
        self.fake.close(window, cx)
    }
}

/// The page over any host, as `page_tests::open` opens it over the fake one.
fn open_over(
    host: Rc<dyn ResourcesHost>,
    tab: Tab,
    cx: &mut TestAppContext,
) -> (Entity<ResourcesPage>, VisualTestContext) {
    use gpui_kit::AppContext as _;
    use nexus_desktop_ui::palette::{Palette, Theme, ThemeChoice};
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Theme(Palette::for_choice(
            ThemeChoice::Dark,
            gpui_kit::WindowAppearance::Dark,
        )))
    });
    let window = cx.add_window(|_, cx| {
        let sampling = cx.new(|_| crate::sampling::Sampling::idle());
        let disk = cx.new(|_| crate::disk_scan::DiskScan::new());
        ResourcesPage::with(host, tab, sampling, disk, cx)
    });
    let page = window.root(cx).expect("the page");
    let visual = VisualTestContext::from_window(*window, cx);
    visual.run_until_parked();
    (page, visual)
}

#[gpui_kit::test]
fn a_list_that_fails_says_so_and_tries_again(cx: &mut TestAppContext) {
    let fake = FakeHost::with(vec![]);
    fake.worktrees
        .borrow_mut()
        // Live: "Can it go?" answers without git.
        .push(worktree("/w/a", None, false, CanGo::InUse, 0).listed);
    let host = Rc::new(Flaky {
        fake,
        fail: Cell::new(true),
    });
    let (page, mut cx) = open_over(host.clone(), Tab::Disk, cx);
    assert!(matches!(
        status(&page, &cx),
        Some(LoadStatus::Problem { ref text, action: Some((ref label, StatusAction::MeasureDiskAgain)) })
            if text == "Couldn't list worktrees" && label == "Try again"
    ));
    assert_eq!(count(&page, &cx), TabCount::Hidden);
    assert!(
        cx.debug_bounds("resources-disk-loading").is_some(),
        "the frame stays, with no endless \"Reading…\""
    );
    host.fail.set(false);
    click(&mut cx, "resources-status-action");
    page.read_with(&cx, |page, cx| {
        let disk = page.disk.read(cx);
        assert!(disk.listed());
        assert_eq!(disk.rows().len(), 1);
    });
    assert!(!matches!(status(&page, &cx), Some(LoadStatus::Problem { .. })));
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

/// Four worktrees: two that can go, one kept, one orphan that can go (toolbar boards T1–T4).
fn toolbar_rows() -> Vec<WorktreeRow> {
    vec![
        worktree("/w/idle", Some("t_idle"), false, CanGo::Pushed, 0),
        worktree("/w/arch", Some("t_arch"), true, CanGo::Pushed, 0),
        worktree("/w/dirty", Some("t_dirty"), false, CanGo::Uncommitted { files: 2 }, 0),
        worktree("/w/orphan", None, false, CanGo::Merged, 0),
    ]
}

fn find(page: &Entity<ResourcesPage>, text: &str, cx: &mut VisualTestContext) {
    page.update(cx, |page, cx| {
        page.disk_ui.find_text = text.into();
        cx.notify();
    });
    cx.run_until_parked();
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

#[gpui_kit::test]
fn the_filter_and_find_narrow_the_list_while_the_counts_stay_whole(cx: &mut TestAppContext) {
    let (page, mut cx) = open(FakeHost::with(vec![]), Tab::Disk, cx);
    set_rows(&page, toolbar_rows(), &mut cx);
    for selector in [
        "resources-disk-filter-All",
        "resources-disk-find",
        "resources-disk-sort",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} is drawn");
    }
    click(&mut cx, "resources-disk-filter-Can go");
    assert!(
        !drawn(&mut cx, "resources-wt-/w/dirty"),
        "a kept worktree hides under Can go"
    );
    assert!(drawn(&mut cx, "resources-wt-/w/idle") && drawn(&mut cx, "resources-wt-/w/orphan"));
    find(&page, "ARCH", &mut cx);
    assert!(drawn(&mut cx, "resources-wt-/w/arch"));
    assert!(
        !drawn(&mut cx, "resources-wt-/w/idle"),
        "find narrows within the filter"
    );
    assert_eq!(page.read_with(&cx, |page, _| page.disk_ui.counts), [4, 3, 1, 1]);
    // Nothing left: one line in the frame, and a way back to every worktree.
    find(&page, "zzz", &mut cx);
    assert!(cx.debug_bounds("resources-wt-no-match").is_some());
    click(&mut cx, "resources-wt-show-all");
    assert!(drawn(&mut cx, "resources-wt-/w/dirty"));
    page.read_with(&cx, |page, _| {
        assert_eq!(page.disk_ui.filter, crate::disk_rules::DiskFilter::All);
        assert!(page.disk_ui.find_text.is_empty());
    });
}

#[gpui_kit::test]
fn the_header_box_picks_shown_rows_that_can_go_and_hidden_picks_drop(cx: &mut TestAppContext) {
    let (page, mut cx) = open(FakeHost::with(vec![]), Tab::Disk, cx);
    set_rows(&page, toolbar_rows(), &mut cx);
    click(&mut cx, "resources-wt-check-all");
    let picked = |cx: &VisualTestContext| -> Vec<String> {
        page.read_with(cx, |page, _| page.disk_ui.picked.iter().cloned().collect())
    };
    assert_eq!(picked(&cx), ["/w/arch", "/w/idle", "/w/orphan"]);
    assert!(cx.debug_bounds("resources-remove-picked").is_some());
    click(&mut cx, "resources-disk-filter-No session");
    assert_eq!(picked(&cx), ["/w/orphan"], "a pick the filter hides drops out");
    click(&mut cx, "resources-wt-check-all");
    assert!(picked(&cx).is_empty(), "with all shown picked, the box clears them");
}
