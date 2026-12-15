//! The Sessions tab over a fake host: the filter, Stop, and the ⋯ menu's actions.

use gpui_kit::{Modifiers, TestAppContext, VisualTestContext};

use crate::page::Tab;
use crate::page_tests::open;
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

#[gpui_kit::test]
fn sort_lists_its_choices(cx: &mut TestAppContext) {
    let (_page, mut cx) = open(rows(), Tab::Sessions, cx);
    let sort = cx.debug_bounds("resources-sort").expect("the sort");
    cx.simulate_mouse_down(sort.center(), gpui_kit::MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    click(&mut cx, "resources-sort-Name");
    assert!(cx.debug_bounds("resources-sort-Name").is_none(), "the menu closed");
}
