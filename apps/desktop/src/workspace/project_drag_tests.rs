//! A real project drag through the drawn sidebar.

use gpui_kit::{Entity, Modifiers, MouseButton, Pixels, Point, Task, TestAppContext, VisualTestContext, point, px};

use super::Spot;
use crate::code::CodeProject;
use crate::workspace::Workspace;

fn project(id: &str, added_at: i64) -> CodeProject {
    CodeProject {
        id: id.into(),
        name: format!("Project {id}"),
        branch: Some("main".into()),
        pinned: false,
        remotes: vec![],
        machine: None,
        added_at,
        empty_workspace: false,
        sessions: vec![],
    }
}

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            crate::workspace::machine_source::MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace
    });
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace.view = crate::workspace::View::Chat;
        // The newest added first: "p1", then "p2".
        workspace.projects = vec![project("p1", 2), project("p2", 1)];
        cx.notify();
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn bounds_center(cx: &mut VisualTestContext, selector: &'static str) -> Point<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center()
}

/// Presses at `from`, moves past the drag threshold and on to `to`.
fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(from + point(px(0.), px(12.)), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_project_dragged_below_another_lands_there_and_keeps_its_place(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let from = bounds_center(cx, "project-drag-code:p1");
    let p2 = cx.debug_bounds("project-drop-code:p2").unwrap();
    let to = point(p2.center().x, p2.bottom() - px(4.));
    drag(cx, from, to);
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(
            workspace.sidebar.state(cx).project_drag.over(),
            Some(&Spot {
                key: "code:p2".into(),
                after: true
            }),
            "the line shows under p2"
        );
    });
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(workspace.groups.groups.project_order(), ["code:p2", "code:p1"]);
        assert!(
            !workspace.sidebar.state(cx).project_drag.is_lifted(),
            "the drag is over"
        );
        assert!(
            !workspace.sidebar.state(cx).folded_projects.contains("p1"),
            "a drag never folds the project it moved"
        );
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let p1 = bounds_center(cx, "project-drag-code:p1").y;
    let p2 = bounds_center(cx, "project-drag-code:p2").y;
    assert!(p2 < p1, "p2 now shows above p1");
}

#[gpui_kit::test]
fn esc_cancels_a_project_drag_and_nothing_lands(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let from = bounds_center(cx, "project-drag-code:p1");
    let p2 = cx.debug_bounds("project-drop-code:p2").unwrap();
    let to = point(p2.center().x, p2.bottom() - px(4.));
    drag(cx, from, to);
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.sidebar.state(cx).project_drag.over().is_some());
        assert!(workspace.cancel_project_drag(window, cx), "a drag went on");
        assert!(!cx.has_active_drag(), "GPUI let go of it too");
        assert!(!workspace.cancel_project_drag(window, cx), "nothing left to cancel");
    });
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, _| {
        assert!(workspace.groups.groups.project_order().is_empty(), "nothing moved");
    });
}

fn section_fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, _, cx| {
        let one = workspace.groups.groups.add_section("One", 1);
        let two = workspace.groups.groups.add_section("Two", 2);
        workspace.groups.groups.set_section_order(&[one, two]);
        cx.notify();
    });
    cx.run_until_parked();
    (workspace, cx)
}

#[gpui_kit::test]
fn dragging_a_section_reorders_the_drawn_list_without_folding_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = section_fixture(cx);
    let from = bounds_center(cx, "project-drag-section:s1");
    let target = cx.debug_bounds("project-drop-section:s2").unwrap();
    let to = point(target.center().x, target.bottom() - px(4.));
    drag(cx, from, to);
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        let names: Vec<_> = workspace
            .groups
            .groups
            .sections()
            .iter()
            .filter(|section| section.id != crate::project_groups::DEFAULT_SECTION)
            .map(|section| section.name.as_str())
            .collect();
        assert_eq!(names, ["Two", "One"]);
        assert!(!workspace.sidebar.state(cx).folded_sections.contains("s1"));
        assert!(!workspace.sidebar.state(cx).project_drag.is_lifted());
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(bounds_center(cx, "project-drag-section:s2").y < bounds_center(cx, "project-drag-section:s1").y);
}

#[gpui_kit::test]
fn escape_cancels_a_section_drag(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = section_fixture(cx);
    let from = bounds_center(cx, "project-drag-section:s1");
    let target = cx.debug_bounds("project-drop-section:s2").unwrap();
    let to = point(target.center().x, target.bottom() - px(4.));
    let before = workspace.read_with(cx, |workspace, _| workspace.groups.groups.sections().to_vec());
    drag(cx, from, to);
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.cancel_project_drag(window, cx));
        assert!(!cx.has_active_drag());
    });
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.groups.groups.sections().to_vec()),
        before
    );
}
