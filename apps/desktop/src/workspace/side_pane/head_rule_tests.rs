//! Headless: one hairline runs under the window's head, across the session and the Workbench, at one y. The session's
//! head and the Workbench's head end on it, and the divider between the panes starts on it.
use super::*;
use crate::workspace::machine_source::MachineSource;
use core::prelude::v1::test;
use gpui_kit::{Bounds, Pixels, TestAppContext, VisualTestContext};

const ID: &str = "head-rule";

fn session(cx: &mut TestAppContext, open: bool, maximized: bool) -> &mut VisualTestContext {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace.code = None;
        workspace.runner = None;
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace.sidebar.open = true;
        let mut view = crate::workspace::code_view::new_code_view(ID.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(ID);
        workspace.side.open = open;
        workspace.side.select_tool(Tool::Files);
        workspace.side.maximized = maximized;
        workspace
    });
    cx.update(|window, _| window.activate_window());
    draw(cx);
    // The slide runs on the motion's clock: draw again once it has settled.
    cx.executor().advance_clock(crate::motion::PANEL * 2);
    draw(cx);
    cx
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// The rule's box: its top edge is the hairline. It reaches the window's right edge.
fn rule(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let rule = bounds(cx, "under-head");
    let viewport = cx.update(|window, _| window.viewport_size().width);
    assert_eq!(rule.right(), viewport, "the rule reaches the window's right edge");
    rule
}

#[gpui_kit::test]
fn the_rule_runs_under_both_heads_and_meets_the_divider(cx: &mut TestAppContext) {
    let cx = session(cx, true, false);
    let rule = rule(cx);
    let head = bounds(cx, "title-bar-content");
    let side_head = bounds(cx, "side-head");
    let pane = bounds(cx, "side-pane");
    assert_eq!(head.bottom(), rule.top(), "the session's head ends on the rule");
    assert_eq!(side_head.bottom(), rule.top(), "the Workbench's head ends on the rule");
    assert_eq!(side_head.size.height, head.size.height, "both heads share one height");
    assert!(
        rule.left() < pane.left() && pane.right() == rule.right(),
        "the rule runs across the session and the Workbench: rule {rule:?}, pane {pane:?}"
    );
    assert_eq!(
        pane.top(),
        rule.top() + px(crate::tokens::HAIRLINE),
        "the divider starts on the rule"
    );
    assert_eq!(
        side_head.left(),
        pane.left(),
        "the divider runs on up through the head at one x"
    );
}

#[gpui_kit::test]
fn the_rule_stays_with_the_workbench_closed(cx: &mut TestAppContext) {
    let cx = session(cx, false, false);
    let rule = rule(cx);
    assert_eq!(bounds(cx, "title-bar-content").bottom(), rule.top());
    assert!(cx.debug_bounds("side-pane").is_none(), "the Workbench is closed");
}

#[gpui_kit::test]
fn the_rule_stays_with_the_workbench_maximized(cx: &mut TestAppContext) {
    let cx = session(cx, true, true);
    let rule = rule(cx);
    assert_eq!(bounds(cx, "side-head").bottom(), rule.top());
    assert_eq!(
        bounds(cx, "side-pane").left(),
        rule.left(),
        "the Workbench fills the area under the rule"
    );
}
