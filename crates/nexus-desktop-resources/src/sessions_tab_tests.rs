//! The Sessions tab over a fake host: the filter, Stop, and the ⋯ menu's actions.

use std::collections::HashMap;

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext};
use nexus_resources::SystemUsage;
use nexus_resources::breakdown::Usage;
use nexus_workbench::cleanup::Listed;

use crate::page::{ResourcesPage, Tab};
use crate::page_tests::open;
use crate::sampling::SamplingEvent;
use crate::session_list::{Measuring, Sort, sort_in_use};
use crate::sessions_tab::{LIVE, MEASURING, NOT_MEASURED, READ_FAILED};
use crate::status::{LoadStatus, StatusAction, TabCount};
use crate::test_host::{FakeHost, session};

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn rows() -> std::rc::Rc<FakeHost> {
    FakeHost::with(vec![
        session("work", true, true, true),
        session("loaded", false, true, true),
        session("old", false, false, true),
    ])
}

#[gpui_kit::test]
fn each_session_shows_and_the_filter_narrows_them(cx: &mut TestAppContext) {
    let (_page, mut cx) = open(rows(), Tab::Sessions, cx);
    for row in [
        "resources-session-work",
        "resources-session-loaded",
        "resources-session-old",
    ] {
        assert!(cx.debug_bounds(row).is_some(), "{row}");
    }
    assert!(cx.debug_bounds("resources-figures").is_some());
    click(&mut cx, "resources-filter-Working");
    assert!(cx.debug_bounds("resources-session-work").is_some());
    assert!(cx.debug_bounds("resources-session-old").is_none());
    click(&mut cx, "resources-filter-Stopped");
    assert!(cx.debug_bounds("resources-session-old").is_some());
    assert!(cx.debug_bounds("resources-session-work").is_none());
}

#[gpui_kit::test]
fn stop_shows_only_while_the_agent_runs(cx: &mut TestAppContext) {
    let host = rows();
    let (_page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    assert!(cx.debug_bounds("resources-stop-old").is_none());
    click(&mut cx, "resources-stop-loaded");
    assert_eq!(host.asked(), vec!["stop loaded".to_string()]);
}

#[gpui_kit::test]
fn the_row_menu_opens_and_archives(cx: &mut TestAppContext) {
    let host = rows();
    let (_page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    // The ⋯ acts on mouse down, as every menu trigger.
    let more = cx.debug_bounds("resources-more-work").expect("the ⋯");
    cx.simulate_mouse_down(more.center(), gpui_kit::MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("resources-menu-stop").is_some(),
        "a working session's menu has Stop"
    );
    click(&mut cx, "resources-menu-archive");
    assert_eq!(host.asked(), vec!["archive work".to_string()]);
    assert!(cx.debug_bounds("resources-menu-archive").is_none(), "the menu closed");
}

/// The first sample lands, with each session's memory.
fn land(page: &Entity<ResourcesPage>, memory: &[(&str, u32)], cx: &mut VisualTestContext) {
    let sessions: HashMap<String, Usage> = memory
        .iter()
        .map(|(id, rss_mb)| {
            let usage = Usage {
                procs: 1,
                rss_mb: *rss_mb,
                ..Usage::default()
            };
            (id.to_string(), usage)
        })
        .collect();
    page.update(cx, |page, cx| {
        page.sampling.update(cx, |sampling, cx| {
            let system = SystemUsage {
                cpus: 8,
                mem_total_mb: 32_000,
                ..SystemUsage::default()
            };
            sampling.land(1_000, system, Vec::new(), sessions);
            cx.emit(SamplingEvent::Sampled);
            cx.notify();
        })
    });
    cx.run_until_parked();
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

#[gpui_kit::test]
fn nothing_says_empty_before_the_list_is_read(cx: &mut TestAppContext) {
    let host = FakeHost::with(Vec::new());
    host.unread.set(true);
    let (page, mut cx) = open(host, Tab::Sessions, cx);
    assert!(!drawn(&mut cx, "resources-empty-No sessions hold anything here"));
    assert!(
        drawn(&mut cx, "resources-session-waiting-0"),
        "the frame waits with placeholder rows"
    );
    assert!(drawn(&mut cx, "resources-session-waiting-2"));
    assert!(drawn(&mut cx, "resources-figure-wait-working"));
    assert!(drawn(&mut cx, "resources-sort"), "the toolbar is drawn");
    page.read_with(&cx, |page, cx| {
        assert_eq!(page.sessions_count(cx), TabCount::Hidden);
        assert_eq!(
            page.sessions_status(cx),
            Some(LoadStatus::Working {
                text: MEASURING.into(),
                progress: None
            })
        );
    });
}

#[gpui_kit::test]
fn the_list_fills_when_the_window_changes_with_no_sample(cx: &mut TestAppContext) {
    let host = FakeHost::with(Vec::new());
    host.unread.set(true);
    let (page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    assert!(!drawn(&mut cx, "resources-session-work"));
    cx.update(|_, cx| host.set_sessions(vec![session("work", true, true, true)], false, cx));
    cx.run_until_parked();
    assert!(
        drawn(&mut cx, "resources-session-work"),
        "the window's change fills the list"
    );
    page.read_with(&cx, |page, cx| {
        assert!(page.sampling.read(cx).latest().is_none(), "no sample landed");
        assert_eq!(page.sessions_count(cx), TabCount::Text("1".into()));
    });
    // A list that is read and empty says so.
    cx.update(|_, cx| host.set_sessions(Vec::new(), false, cx));
    cx.run_until_parked();
    assert!(drawn(&mut cx, "resources-empty-No sessions hold anything here"));
}

#[gpui_kit::test]
fn a_computer_that_cant_measure_says_so(cx: &mut TestAppContext) {
    let (page, mut cx) = open(rows(), Tab::Sessions, cx);
    page.update(&mut cx, |page, cx| {
        page.sampling
            .update(cx, |_, cx| cx.emit(SamplingEvent::Failed("no /proc".into())))
    });
    cx.run_until_parked();
    assert!(drawn(&mut cx, "resources-figure-unmeasured-memory"));
    assert!(drawn(&mut cx, "resources-figure-unmeasured-cpu"));
    assert!(
        !drawn(&mut cx, "resources-wait-memory-work"),
        "the cells read –, not a placeholder"
    );
    page.read_with(&cx, |page, cx| {
        let status = page.sessions_status(cx);
        if cfg!(target_os = "linux") {
            assert_eq!(
                status,
                Some(LoadStatus::Problem {
                    text: READ_FAILED.into(),
                    action: Some(("Try again".into(), StatusAction::RetrySessions)),
                })
            );
        } else {
            assert_eq!(
                status,
                Some(LoadStatus::Problem {
                    text: NOT_MEASURED.into(),
                    action: None
                })
            );
        }
        assert_eq!(page.measuring(cx), Measuring::Failed);
        // The default sort, Memory, falls back to Worktree.
        assert_eq!(
            sort_in_use(page.sessions_ui.sort, Measuring::Failed),
            Some(Sort::Worktree)
        );
    });
}

#[gpui_kit::test]
fn a_live_row_waits_for_its_numbers_and_a_stopped_row_shows_its_zero(cx: &mut TestAppContext) {
    let host = rows();
    host.hold_back.set(true);
    let (page, mut cx) = open(host, Tab::Sessions, cx);
    assert!(drawn(&mut cx, "resources-wait-memory-work"));
    assert!(drawn(&mut cx, "resources-wait-cpu-loaded"));
    assert!(
        !drawn(&mut cx, "resources-wait-memory-old"),
        "a stopped row keeps its real 0"
    );
    assert!(
        drawn(&mut cx, "resources-wait-hold-loaded"),
        "Loaded waits for its reason"
    );
    assert!(drawn(&mut cx, "resources-figure-wait-memory"));
    assert!(
        !drawn(&mut cx, "resources-figure-wait-working"),
        "Agents working needs no sample"
    );
    land(&page, &[("work", 300), ("loaded", 200)], &mut cx);
    assert!(!drawn(&mut cx, "resources-wait-memory-work"));
    assert!(!drawn(&mut cx, "resources-wait-cpu-loaded"));
    assert!(!drawn(&mut cx, "resources-figure-wait-memory"));
    page.read_with(&cx, |page, cx| {
        assert_eq!(
            page.sessions_status(cx),
            Some(LoadStatus::Done {
                text: LIVE.into(),
                action: None
            })
        );
    });
}

#[gpui_kit::test]
fn a_worktree_waits_for_its_size_and_none_reads_a_dash(cx: &mut TestAppContext) {
    let mut bare = session("bare", false, true, false);
    bare.title = "No worktree".into();
    let host = FakeHost::with(vec![session("work", true, true, true), bare]);
    let (page, mut cx) = open(host, Tab::Sessions, cx);
    page.update(&mut cx, |page, cx| {
        let row = crate::disk_rules::WorktreeRow {
            listed: Listed {
                path: "/w/work".into(),
                branch: Some("nexus/work".into()),
                thread_id: Some("work".into()),
                title: None,
                archived: false,
                updated_at: None,
                live: true,
                missing: false,
            },
            size: None,
            can_go: None,
            output_changed: None,
            review: false,
        };
        page.disk.update(cx, |disk, cx| {
            disk.set(vec![row], crate::disk_rules::Folders::default());
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(drawn(&mut cx, "resources-wait-worktree-work"), "measuring its size");
    assert!(!drawn(&mut cx, "resources-wait-worktree-bare"), "no worktree reads –");
}

#[gpui_kit::test]
fn the_first_value_lands_without_a_tick(cx: &mut TestAppContext) {
    let (page, mut cx) = open(rows(), Tab::Sessions, cx);
    assert!(drawn(&mut cx, "resources-wait-memory-work"), "None draws a placeholder");
    land(&page, &[("work", 300)], &mut cx);
    // The first value replaces the placeholder at once: the tween is new, so it sits at its target, not 0.
    assert!(!drawn(&mut cx, "resources-wait-memory-work"));
    land(&page, &[("work", 900)], &mut cx);
    assert!(
        !drawn(&mut cx, "resources-wait-memory-work"),
        "later values tick in place"
    );
}

#[gpui_kit::test]
fn the_list_goes_by_state_until_the_first_sample_then_by_the_sort(cx: &mut TestAppContext) {
    let mut work = session("work", true, true, true);
    work.updated_at = 10;
    let mut loaded = session("loaded", false, true, true);
    loaded.updated_at = 30;
    let mut old = session("old", false, false, true);
    old.updated_at = 50;
    let (page, mut cx) = open(FakeHost::with(vec![old, loaded, work]), Tab::Sessions, cx);
    let shown = |page: &Entity<ResourcesPage>, cx: &mut VisualTestContext| {
        page.read_with(cx, |page, _| page.sessions_ui.shown.clone())
    };
    assert_eq!(shown(&page, &mut cx), vec!["work", "loaded", "old"]);
    land(&page, &[("work", 100), ("loaded", 900)], &mut cx);
    assert_eq!(shown(&page, &mut cx), vec!["loaded", "work", "old"], "by memory");
}

/// A working dot asks for a frame about 30 times a second, and GPUI draws the page on each. Those frames must only
/// read the cached list: none computes it again.
#[gpui_kit::test]
fn a_working_dot_draws_frames_without_computing_the_list_again(cx: &mut TestAppContext) {
    let (page, mut cx) = open(rows(), Tab::Sessions, cx);
    page.read_with(&cx, |page, _| {
        assert!(
            page.sessions_ui.derived.dots.contains_key("work"),
            "the working row has its dot view"
        );
        assert!(!page.sessions_ui.derived.dots.contains_key("loaded"));
    });
    let counts = |page: &Entity<ResourcesPage>, cx: &mut VisualTestContext| {
        page.read_with(cx, |page, _| (page.renders, page.sessions_ui.derived.computed))
    };
    let (renders, computed) = counts(&page, &mut cx);
    // The dot's frames come from a timer (`with_max_fps`): moving the clock draws them.
    for _ in 0..6 {
        cx.executor().advance_clock(std::time::Duration::from_millis(40));
        cx.run_until_parked();
    }
    let (renders_after, computed_after) = counts(&page, &mut cx);
    assert!(renders_after > renders, "the dot's frames draw the page");
    assert_eq!(computed_after, computed, "no frame computes the list again");
}

#[gpui_kit::test]
fn sort_lists_its_choices(cx: &mut TestAppContext) {
    let (_page, mut cx) = open(rows(), Tab::Sessions, cx);
    let sort = cx.debug_bounds("resources-sort").expect("the sort");
    cx.simulate_mouse_down(sort.center(), gpui_kit::MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    click(&mut cx, "resources-sort-Name");
    assert!(cx.debug_bounds("resources-sort-Name").is_none(), "the menu closed");
}
