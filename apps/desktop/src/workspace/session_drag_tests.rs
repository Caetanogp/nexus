//! A real drag through the drawn sidebar: the pointer presses on a session row, moves, and lets go.

use gpui_kit::{Entity, Modifiers, MouseButton, Pixels, Point, Task, TestAppContext, VisualTestContext, point, px};

use super::{Phase, Place, Target};
use crate::code::{CodeProject, CodeSession};
use crate::workspace::Workspace;

fn session(id: &str, updated_at: i64) -> CodeSession {
    let summary = serde_json::from_value(serde_json::json!({
        "id": id, "projectId": "p", "title": format!("Session {id}"), "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
        "nexusSessions": [], "contextTokens": null, "contextWindow": null,
        "createdAt": 0, "updatedAt": updated_at, "archived": false
    }))
    .unwrap();
    CodeSession::of(summary)
}

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    fixture_with(cx, |_, _| {})
}

/// The fixture, with its sessions changed by `change` before the sidebar draws them.
fn fixture_with(
    cx: &mut TestAppContext,
    change: impl FnOnce(&mut Workspace, &mut gpui_kit::Context<Workspace>),
) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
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
        workspace.projects = vec![CodeProject {
            id: "p".into(),
            name: "Gateway".into(),
            branch: Some("main".into()),
            pinned: false,
            remotes: vec![],
            machine: None,
            added_at: 0,
            sessions: vec![session("a", 3), session("b", 2), session("c", 1)],
            empty_workspace: false,
        }];
        change(workspace, cx);
        cx.notify();
    });
    cx.run_until_parked();
    (workspace, cx)
}

/// The targets that open during a drag (an empty group, the snooze presets) open with `motion::reveal`, which eases on
/// the wall clock, not the test's. With motion reduced they open at once, so the pointer finds them where they rest
/// however fast the test runs. Not for the spring tests: those time the rest itself.
fn open_targets_at_once(cx: &mut VisualTestContext) {
    cx.update(|_, cx| cx.set_reduce_motion(true));
}

fn center(cx: &mut VisualTestContext, selector: &'static str) -> Point<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center()
}

/// Presses at `from`, moves past the drag threshold and on to `to`, and lets go there.
fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(from + point(px(0.), px(12.)), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_session_dragged_below_another_lands_there_and_keeps_its_place(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let from = center(cx, "session-drag-a");
    let c = cx.debug_bounds("session-drag-c").unwrap();
    // The lower half of "c": "a" goes after it.
    let to = point(c.center().x, c.bottom() - px(4.));
    drag(cx, from, to);
    workspace.update_in(cx, |workspace, _, cx| {
        assert!(
            matches!(
                workspace.sidebar.state(cx).session_drag.phase().over(),
                Some((_, Target::Row(spot))) if spot.id == "c" && spot.after
            ),
            "the line shows under c"
        );
    });
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(workspace.groups.groups.session_order("p"), ["b", "c", "a"]);
        assert_eq!(
            *workspace.sidebar.state(cx).session_drag.phase(),
            Phase::Idle,
            "the drag is over"
        );
        assert!(
            !matches!(&workspace.view, crate::workspace::View::Code(_)),
            "a drag never opens the session it moved"
        );
    });
    // Drawn again once the rows have glided to their places (`sidebar_hold.rs`), the project keeps the order it was
    // given.
    cx.executor().advance_clock(crate::motion::UI_LONG * 2);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let order = ["a", "b", "c"].map(|id| {
        let selector: &'static str = match id {
            "a" => "session-drag-a",
            "b" => "session-drag-b",
            _ => "session-drag-c",
        };
        (center(cx, selector).y, id)
    });
    let mut sorted = order;
    sorted.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap());
    assert_eq!(sorted.map(|(_, id)| id), ["b", "c", "a"]);
}

#[gpui_kit::test]
fn a_session_dropped_among_the_pinned_ones_lands_there_pinned(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture_with(cx, |workspace, _| {
        workspace.projects[0].sessions[0].pinned = true;
    });
    // "a" is pinned, on top; "c" goes over it.
    let from = center(cx, "session-drag-c");
    let a = cx.debug_bounds("session-drag-a").unwrap();
    let to = point(a.center().x, a.top() + px(4.));
    drag(cx, from, to);
    workspace.update_in(cx, |workspace, _, cx| {
        let over = workspace
            .sidebar
            .state(cx)
            .session_drag
            .phase()
            .over()
            .map(|(_, target)| target.clone());
        let Some(Target::Row(spot)) = over else {
            panic!("over a's row, not {over:?}");
        };
        assert_eq!((spot.id.as_str(), spot.after, spot.pinned), ("a", false, true));
    });
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(workspace.groups.groups.session_order("p"), ["c", "a", "b"]);
        assert_eq!(*workspace.sidebar.state(cx).session_drag.phase(), Phase::Idle);
    });
}

#[gpui_kit::test]
fn a_session_dropped_on_a_section_head_lights_the_whole_section_and_the_pin_still_leads(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let mut week = String::new();
    let (workspace, cx) = fixture_with(cx, |workspace, _| {
        // "c" is pinned and in the section; "a" comes in over its head.
        workspace.projects[0].sessions[2].pinned = true;
        let groups = &mut workspace.groups.groups;
        week = groups.add_section("Release week", 1);
        groups.file_in_section("b", Some(&week));
        groups.file_in_section("c", Some(&week));
    });
    let head: &'static str = format!("session-drop-zone-section-head-{week}").leak();
    let lit: &'static str = format!("session-drop-lit-{week}").leak();
    // "b" and "c" just left the project for the section: let its rows settle.
    cx.executor().advance_clock(crate::motion::UI_LONG * 2);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let from = center(cx, "session-drag-a");
    let to = center(cx, head);
    drag(cx, from, to);
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(
            workspace
                .sidebar
                .state(cx)
                .session_drag
                .phase()
                .over()
                .map(|(_, target)| target.clone()),
            Some(Target::Section(week.clone()))
        );
    });
    // One light over the head and the rows under it, not the head alone.
    let whole = cx.debug_bounds(lit).expect("the section is drawn as one");
    for part in [head, "session-drag-b", "session-drag-c"] {
        let bounds = cx.debug_bounds(part).unwrap();
        assert!(
            whole.top() <= bounds.top() && bounds.bottom() <= whole.bottom(),
            "{part} is inside the lit section"
        );
    }
    // The light starts at the head: the gap over the section stays outside it.
    let head_top = cx.debug_bounds(head).unwrap().top();
    assert_eq!(whole.top(), head_top, "no gap between the light's top and the head");
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    // The rows take their new places when drawn (`sidebar_hold.rs`), then glide there.
    // A test window runs no frames, so each draw here stands for the frame a moving row asks for.
    for _ in 0..3 {
        workspace.update_in(cx, |workspace, _, cx| {
            workspace.sidebar.edit(cx, |_, cx| cx.notify());
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.executor().advance_clock(crate::motion::UI_LONG * 2);
        cx.run_until_parked();
    }
    workspace.update_in(cx, |workspace, _, _| {
        assert_eq!(
            workspace.groups.groups.section_of("a").map(|s| s.id.clone()),
            Some(week.clone())
        );
    });
    // The pointer still rests on the section, so the sidebar holds its rows: the dropped one shows all the same.
    // Pinned "c" leads the section; "a" lands on top of the unpinned ones.
    let c = center(cx, "session-drag-c").y;
    let a = center(cx, "session-drag-a").y;
    let b = center(cx, "session-drag-b").y;
    assert!(c < a && a < b, "pinned c leads the dropped a and unpinned b");
}

#[gpui_kit::test]
fn an_open_settled_group_takes_a_session_dropped_on_its_rows(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture_with(cx, |workspace, cx| {
        workspace.projects[0].sessions[2].settled = true;
        workspace
            .sidebar
            .edit(cx, |sidebar, _| sidebar.open_aside.insert(crate::code::Aside::Settled));
    });
    let from = center(cx, "session-drag-a");
    let settled_row = center(cx, "session-drag-c");
    drag(cx, from, settled_row);
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(
            workspace
                .sidebar
                .state(cx)
                .session_drag
                .phase()
                .over()
                .map(|(_, target)| target),
            Some(&Target::Group(Place::Aside(crate::code::Aside::Settled))),
            "a settled row is part of its group's target"
        );
    });
}

#[gpui_kit::test]
fn a_closed_group_springs_open_while_a_session_rests_over_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture_with(cx, |workspace, _| {
        workspace.projects[0].sessions[2].settled = true;
    });
    let from = center(cx, "session-drag-a");
    let head = center(cx, "session-drop-zone-Aside(Settled)");
    drag(cx, from, head);
    workspace.update_in(cx, |workspace, _, cx| {
        assert!(
            !workspace
                .sidebar
                .state(cx)
                .open_aside
                .contains(&crate::code::Aside::Settled),
            "not at once"
        );
    });
    cx.executor()
        .advance_clock(crate::workspace::session_drag_edge::SPRING * 2);
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert!(
            workspace
                .sidebar
                .state(cx)
                .open_aside
                .contains(&crate::code::Aside::Settled),
            "it opened while the session rested over it"
        );
    });
}

#[gpui_kit::test]
fn esc_cancels_a_drag_and_nothing_lands(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let from = center(cx, "session-drag-a");
    let c = cx.debug_bounds("session-drag-c").unwrap();
    let to = point(c.center().x, c.bottom() - px(4.));
    drag(cx, from, to);
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.sidebar.state(cx).session_drag.phase().over().is_some());
        assert!(workspace.cancel_session_drag(window, cx), "a drag went on");
        assert_eq!(*workspace.sidebar.state(cx).session_drag.phase(), Phase::Idle);
        assert!(!cx.has_active_drag(), "GPUI let go of it too");
        assert!(!workspace.cancel_session_drag(window, cx), "nothing left to cancel");
    });
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, _| {
        assert!(
            workspace.groups.groups.session_order("p").is_empty(),
            "the cancelled drag moved nothing"
        );
    });
}

#[gpui_kit::test]
fn a_picked_row_carries_the_other_picked_sessions(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let chord = if cfg!(target_os = "macos") {
        Modifiers::command()
    } else {
        Modifiers::control()
    };
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.pick_click("a", chord, cx);
        workspace.pick_click("b", chord, cx);
    });
    cx.run_until_parked();
    let from = center(cx, "session-drag-a");
    let c = cx.debug_bounds("session-drag-c").unwrap();
    let to = point(c.center().x, c.bottom() - px(4.));
    drag(cx, from, to);
    workspace.update_in(cx, |workspace, _, cx| {
        let drag = workspace
            .sidebar
            .state(cx)
            .session_drag
            .drag(cx)
            .expect("a drag goes on");
        let carried: Vec<&str> = drag.all().map(|one| one.id.as_str()).collect();
        assert_eq!(carried, ["a", "b"], "the dragged one first, then the picked one");
    });
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(workspace.groups.groups.session_order("p"), ["c", "a", "b"]);
        assert!(
            !workspace.sidebar.state(cx).filter.picked.has("a"),
            "the drop let go of the picked rows"
        );
    });
}

#[gpui_kit::test]
fn resting_over_snoozed_shows_its_presets_as_targets(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    open_targets_at_once(cx);
    let from = center(cx, "session-drag-a");
    drag(cx, from, from + point(px(0.), px(40.)));
    cx.executor().advance_clock(crate::motion::COLLAPSE * 2);
    cx.run_until_parked();
    let head = center(cx, "session-drop-zone-Aside(Snoozed)");
    cx.simulate_mouse_move(head, MouseButton::Left, Modifiers::default());
    cx.executor()
        .advance_clock(crate::workspace::session_drag_edge::SPRING * 2);
    cx.executor().advance_clock(crate::motion::COLLAPSE * 2);
    cx.run_until_parked();
    let (label, at) = workspace.update_in(cx, |workspace, _, cx| {
        let presets = workspace
            .sidebar
            .state(cx)
            .session_drag
            .presets
            .clone()
            .expect("the presets opened");
        presets[0]
    });
    let selector: &'static str = Box::leak(format!("session-drop-zone-snooze-{label}").into_boxed_str());
    let preset = center(cx, selector);
    cx.simulate_mouse_move(preset, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(
            workspace
                .sidebar
                .state(cx)
                .session_drag
                .phase()
                .over()
                .map(|(_, target)| target),
            Some(&Target::SnoozeUntil(at))
        );
    });
    cx.simulate_mouse_up(preset, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(*workspace.sidebar.state(cx).session_drag.phase(), Phase::Idle);
        assert!(
            workspace.sidebar.state(cx).session_drag.presets.is_none(),
            "they close when the drag ends"
        );
    });
}

#[gpui_kit::test]
fn an_empty_settled_group_opens_as_a_target_only_during_a_drag(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    open_targets_at_once(cx);
    let zone = "session-drop-zone-Aside(Settled)";
    let closed = cx.debug_bounds(zone).map(|bounds| bounds.size.height);
    assert!(
        closed.is_none_or(|height| height < px(1.)),
        "at rest an empty Settled takes no room"
    );
    let from = center(cx, "session-drag-b");
    drag(cx, from, from + point(px(0.), px(40.)));
    // The zone folds open over `motion::COLLAPSE`.
    cx.executor().advance_clock(crate::motion::COLLAPSE * 2);
    cx.run_until_parked();
    let open = cx.debug_bounds(zone).expect("Settled opens during the drag");
    assert!(open.size.height > px(1.));
    let target = open.center();
    cx.simulate_mouse_move(target, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(
            workspace
                .sidebar
                .state(cx)
                .session_drag
                .phase()
                .over()
                .map(|(_, target)| target),
            Some(&Target::Group(Place::Aside(crate::code::Aside::Settled)))
        );
    });
    cx.simulate_mouse_up(target, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(*workspace.sidebar.state(cx).session_drag.phase(), Phase::Idle);
        assert!(
            workspace.groups.groups.session_order("p").is_empty(),
            "settling moves no session in its project"
        );
    });
}
