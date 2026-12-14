//! Headless: the bottom panel's transitions on the New session screen, with its flag on, view-test shells and no shell
//! processes.
//! Its layout file is under the test process's own folder (`paths::test_root`).
use super::bottom_layout::{Layout, Show};
use super::*;
use core::prelude::v1::test;
use gpui_kit::{KeyBinding, Modifiers, MouseButton, TestAppContext, VisualTestContext, point};

const TOGGLE: &str = "ctrl-`";
const MAXIMIZE: &str = "ctrl-shift-`";

fn screen(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    cx.update(|cx| cx.set_reduce_motion(true));
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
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
        workspace.code = None;
        workspace.runner = None;
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace.view = View::NewCode;
        workspace.code_form.project = None;
        workspace.side.terminal_factory = TerminalSet::for_view_test;
        workspace.side.bottom_beta = true;
        workspace
    });
    cx.update(|_, cx| {
        cx.bind_keys([
            KeyBinding::new(TOGGLE, ToggleTerminal, Some("Workspace")),
            KeyBinding::new(MAXIMIZE, MaximizeTerminal, Some("Workspace")),
        ])
    });
    workspace.update_in(cx, |workspace, window, cx| {
        window.activate_window();
        window.focus(&workspace.focus, cx);
    });
    draw(cx);
    (workspace, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

fn layout(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Layout {
    workspace.read_with(cx, |workspace, _| workspace.bottom_layout())
}

fn shown(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |workspace, _| workspace.bottom_terminal().is_some())
}

#[gpui_kit::test]
fn ctrl_backtick_shows_the_panel_and_hides_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = screen(cx);
    assert!(!shown(&workspace, cx));
    assert!(cx.debug_bounds("bottom-panel").is_none());

    cx.simulate_keystrokes(TOGGLE);
    draw(cx);
    assert!(shown(&workspace, cx));
    assert_eq!(layout(&workspace, cx).show, Show::Shown);
    let panel = cx.debug_bounds("bottom-panel").expect("the panel");
    let surface = cx.debug_bounds("terminal-surface").expect("its shell");
    assert!(surface.top() >= panel.top() && surface.bottom() <= panel.bottom());
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.side_terminal_focused(window, cx), "the shell has the keys");
        assert!(!workspace.side.showing(Tool::Terminal), "not in the Workbench");
    });

    cx.simulate_keystrokes(TOGGLE);
    draw(cx);
    assert!(!shown(&workspace, cx));
    assert_eq!(layout(&workspace, cx).show, Show::Hidden);
    assert!(cx.debug_bounds("bottom-panel").is_none());
    workspace.update_in(cx, |workspace, _, _| workspace.side.clear_private_terminals());
}

#[gpui_kit::test]
fn maximize_takes_the_workspace_and_a_toggle_while_maximized_hides_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = screen(cx);
    // Hidden → maximized: it shows first.
    cx.simulate_keystrokes(MAXIMIZE);
    draw(cx);
    assert_eq!(layout(&workspace, cx).show, Show::Maximized);
    let under = cx.debug_bounds("under-head").expect("the workspace under the head");
    let full = cx.debug_bounds("bottom-panel").expect("the panel");
    assert!(
        full.size.height >= under.size.height - gpui_kit::px(2.),
        "{full:?} in {under:?}"
    );
    assert!(cx.debug_bounds("bottom-panel-resize").is_none(), "no edge to drag");

    // Maximized → shown at its own height.
    cx.simulate_keystrokes(MAXIMIZE);
    draw(cx);
    assert_eq!(layout(&workspace, cx).show, Show::Shown);
    let own = cx.debug_bounds("bottom-panel").unwrap();
    assert!(own.size.height < full.size.height);

    // Shown → maximized, then ⌃` hides it, and the next show is its own height.
    cx.simulate_keystrokes(MAXIMIZE);
    cx.simulate_keystrokes(TOGGLE);
    draw(cx);
    assert!(!shown(&workspace, cx));
    assert_eq!(layout(&workspace, cx).show, Show::Hidden);
    cx.simulate_keystrokes(TOGGLE);
    draw(cx);
    assert_eq!(layout(&workspace, cx).show, Show::Shown);
    assert_eq!(cx.debug_bounds("bottom-panel"), Some(own));
    workspace.update_in(cx, |workspace, _, _| workspace.side.clear_private_terminals());
}

#[gpui_kit::test]
fn the_top_edge_resizes_and_reset_layout_restores_the_default(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = screen(cx);
    cx.simulate_keystrokes(TOGGLE);
    draw(cx);
    let before = cx.debug_bounds("bottom-panel").unwrap();
    let from = cx.debug_bounds("bottom-panel-resize").expect("its top edge").center();
    let to = from + point(gpui_kit::px(0.), gpui_kit::px(-80.));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        from + point(gpui_kit::px(12.), gpui_kit::px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    draw(cx);
    let taller = cx.debug_bounds("bottom-panel").unwrap();
    assert!(
        taller.size.height >= before.size.height + gpui_kit::px(70.),
        "{before:?} -> {taller:?}"
    );
    assert!(layout(&workspace, cx).height.is_some());

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_reset_layout(&ResetLayout, window, cx)
    });
    draw(cx);
    assert_eq!(layout(&workspace, cx), Layout::default());
    assert!(!shown(&workspace, cx), "the default is hidden");
    cx.simulate_keystrokes(TOGGLE);
    draw(cx);
    assert_eq!(
        cx.debug_bounds("bottom-panel").unwrap().size.height,
        before.size.height,
        "back to a third"
    );
    workspace.update_in(cx, |workspace, _, _| workspace.side.clear_private_terminals());
}

#[gpui_kit::test]
fn a_saved_layout_shows_the_panel_when_its_screen_opens(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = screen(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let key = workspace.layout_key();
        workspace.side.bottom.layouts.set(
            &key,
            Layout {
                show: Show::Shown,
                height: Some(200.),
            },
        );
        // Another screen, then this one again.
        workspace.side.bottom.close_all();
        workspace.sync_side(window, cx);
    });
    draw(cx);
    assert!(shown(&workspace, cx), "the saved layout brings it back");
    assert_eq!(cx.debug_bounds("bottom-panel").unwrap().size.height, gpui_kit::px(200.));
    workspace.update_in(cx, |workspace, _, _| workspace.side.clear_private_terminals());
}

#[gpui_kit::test]
fn the_terminal_tool_and_new_terminal_open_the_panel_not_the_workbench(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = screen(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.pick_tool(Tool::Terminal, window, cx);
        assert!(workspace.bottom_terminal().is_some());
        assert!(!workspace.side.showing(Tool::Terminal));
        assert!(!workspace.side.has_terminal(), "no Terminal tab without Commands");
        workspace.new_side_terminal(window, cx);
        let set = workspace.bottom_terminal().unwrap().clone();
        assert_eq!(set.read(cx).listed(cx).len(), 2, "a second terminal, as a tab");
        workspace.run_in_side_terminal("npm test", Some("Test"), window, cx);
        assert_eq!(set.read(cx).listed(cx).len(), 3);
    });
    draw(cx);
    assert!(shown(&workspace, cx), "the panel stays after the draw");
    assert!(cx.debug_bounds("bottom-panel").is_some(), "the panel is drawn");
    assert!(
        cx.debug_bounds("terminal-surface").is_some(),
        "the chosen terminal draws in the panel"
    );
    workspace.update_in(cx, |workspace, _, _| workspace.side.clear_private_terminals());
}
