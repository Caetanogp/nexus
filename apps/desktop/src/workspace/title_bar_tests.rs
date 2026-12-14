//! The session's title is a cached view (`title_bar.rs`): typing leaves it as drawn, and what it shows draws it again.

use super::super::pane::{Region, drawn};
use crate::palette::ThemeChoice;
use crate::workspace::{Auth, View, Workspace};
use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};

/// A signed-in window on a saved chat, its composer focused, drawn once.
fn window(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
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
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.auth = Auth::SignedIn;
        workspace.view = View::Chat;
        workspace
            .open_chat
            .edit_head(cx, |head| head.show(Some("chat-1".into()), "Trip plans".into()));
        workspace.composer.text.update(cx, |text, cx| text.focus(window, cx));
        cx.notify();
    });
    draw(cx);
    (workspace, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

#[gpui_kit::test]
fn typing_in_the_composer_leaves_the_title_as_drawn(cx: &mut TestAppContext) {
    let (_workspace, cx) = window(cx);
    assert!(drawn::count(Region::TitleBar) > 0, "the title drew with the window");
    // The first key makes the draft non-empty, which the Workspace shows (Send, the placeholder): the title may draw.
    cx.simulate_input("h");
    draw(cx);
    let before = drawn::count(Region::TitleBar);
    for key in ["e", "y", "!"] {
        cx.simulate_input(key);
        draw(cx);
    }
    assert_eq!(
        drawn::count(Region::TitleBar),
        before,
        "typed keys drew the title again"
    );
}

#[gpui_kit::test]
fn a_new_chat_title_draws_the_title_again(cx: &mut TestAppContext) {
    let (workspace, cx) = window(cx);
    let before = drawn::count(Region::TitleBar);
    workspace.update(cx, |workspace, cx| {
        workspace
            .open_chat
            .edit_head(cx, |head| head.set_title("Trip plans, day two".into()));
        cx.notify();
    });
    draw(cx);
    assert!(
        drawn::count(Region::TitleBar) > before,
        "the renamed chat's title did not draw"
    );
    workspace.update(cx, |workspace, cx| {
        assert_eq!(workspace.open_chat.head(cx).title().as_ref(), "Trip plans, day two");
    });
}

#[gpui_kit::test]
fn a_theme_switch_draws_the_title_in_its_colours(cx: &mut TestAppContext) {
    let (workspace, cx) = window(cx);
    for (choice, dark) in [
        (ThemeChoice::Dark, true),
        (ThemeChoice::Light, false),
        (ThemeChoice::Dark, true),
    ] {
        let before = drawn::count(Region::TitleBar);
        workspace.update(cx, |workspace, cx| workspace.set_theme(choice, cx));
        draw(cx);
        assert!(
            drawn::count(Region::TitleBar) > before,
            "{choice:?}: the title did not draw again"
        );
        let drawn_dark = workspace.read_with(cx, |workspace, cx| workspace.title_bar.read(cx).drawn_dark);
        assert_eq!(
            drawn_dark,
            Some(dark),
            "{choice:?}: the title kept the old theme's colours"
        );
    }
}
