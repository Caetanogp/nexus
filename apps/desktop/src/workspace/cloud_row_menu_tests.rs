//! A cloud session whose machine sleeps and was not read yet, drawn by the real workspace. Its stand-in row opens the
//! session menu from "…" on hover and from a right-click, as a read row does, and the top bar's title opens it too.
//! The menu offers what works without the machine, and never this computer's editor or its sleep.
use core::prelude::v1::test;

use gpui_kit::{Bounds, Entity, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext};

use crate::cloud::CloudState;
use crate::code::cloud_children::tests;
use crate::workspace::code_view::CodeView;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{Auth, View, Workspace};

/// No project here; one sleeping cloud machine, not read, with Gateway's session `cs_1`. `thread`: the session's id
/// on its machine, when this device's start learned it.
fn fixture<'a>(cx: &'a mut TestAppContext, thread: Option<&str>) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let thread = thread.map(str::to_string);
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        let mut machine = tests::machine("cm_1", "cs_1", CloudState::Sleeping);
        machine.read = false;
        machine.info.title = Some("Fix login redirect".into());
        machine.info.thread_id = thread;
        workspace.cloud_machines = vec![machine];
        workspace
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> Option<Bounds<Pixels>> {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector)
}

/// What works before the machine is read, and what never shows for a cloud session.
fn assert_unread_menu(cx: &mut VisualTestContext, open: bool, change: bool) {
    for selector in ["session-copy-id-cs_1", "session-archive-cs_1", "session-delete-cs_1"] {
        assert!(drawn(cx, selector).is_some(), "{selector} shows");
    }
    assert_eq!(drawn(cx, "session-open-cs_1").is_some(), open, "Open");
    assert_eq!(drawn(cx, "session-rename-cs_1").is_some(), change, "Rename");
    assert_eq!(drawn(cx, "session-pin-cs_1").is_some(), change, "Pin");
    for selector in [
        "session-open-editor-cs_1",
        "session-keep-awake-cs_1",
        "session-fork-cs_1",
        "session-export-cs_1",
        "session-snooze-cs_1",
        "session-select-cs_1",
    ] {
        assert!(drawn(cx, selector).is_none(), "{selector} does not show");
    }
}

#[gpui_kit::test]
fn a_right_click_on_a_sleeping_cloud_row_opens_its_menu(cx: &mut TestAppContext) {
    let (_, cx) = fixture(cx, None);
    let row = drawn(cx, "cloud-cm_1").expect("the stand-in row");
    assert!(drawn(cx, "session-menu-cs_1").is_none() && drawn(cx, "session-delete-cs_1").is_none());
    cx.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::none());
    // Without the machine's own session id, Rename and Pin cannot reach it.
    assert_unread_menu(cx, true, false);
    assert!(
        drawn(cx, "session-more-cs_1").is_some(),
        "\"…\" stays while its menu is open"
    );
}

#[gpui_kit::test]
fn the_more_button_shows_on_hover_and_opens_the_menu(cx: &mut TestAppContext) {
    let (_, cx) = fixture(cx, Some("t_1"));
    let row = drawn(cx, "cloud-cm_1").expect("the stand-in row");
    assert!(drawn(cx, "cloud-asleep-cm_1").is_some(), "the moon at rest");
    cx.simulate_mouse_move(row.center(), None, Modifiers::none());
    let more = drawn(cx, "session-more-cs_1").expect("\"…\" on hover");
    assert!(more.right() <= row.right(), "\"…\" sits at the row's end");
    assert!(drawn(cx, "session-delete-cs_1").is_none(), "a hover opens nothing");
    cx.simulate_mouse_down(more.center(), MouseButton::Left, Modifiers::none());
    // The machine's own session id is known: Rename and Pin wake it.
    assert_unread_menu(cx, true, true);
}

#[gpui_kit::test]
fn the_top_bar_title_opens_the_same_menu_for_a_session_not_read_yet(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx, None);
    workspace.update_in(cx, |workspace, window, cx| {
        let mut view = CodeView::new("cs_1".into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        cx.notify();
    });
    let title = drawn(cx, "code-title").expect("the open session's title");
    cx.simulate_mouse_down(title.center(), MouseButton::Left, Modifiers::none());
    // It is open already: no Open.
    assert_unread_menu(cx, false, false);
}
