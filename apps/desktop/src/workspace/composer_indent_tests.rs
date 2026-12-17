//! Tab and Shift+Tab in the Code composer (`Workspace::indent_list_item`): a list item nests and lifts, the caret
//! and selection follow, and a line that is not a list item, or a view that is not Code, keeps the key's default.

use super::super::machine_source::MachineSource;
use super::super::{Auth, View, Workspace};
use core::prelude::v1::test;
use gpui_kit::*;
use std::ops::Range;
use std::sync::Arc;

fn fixture(
    view: impl FnOnce(&mut Window, &mut Context<Workspace>) -> View,
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace.auth = Auth::SignedIn;
        // No store read: the test sets the transcript itself.
        workspace._code_poll = Task::ready(());
        workspace.view = view(window, cx);
        workspace
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn code_view(window: &mut Window, cx: &mut Context<Workspace>) -> View {
    let mut view = crate::workspace::code_view::new_code_view("composer-indent-test".into(), window, cx);
    view.loaded = true;
    View::Code(view)
}

/// Types `text` with the selection on `selection`, presses Tab (or Shift+Tab), and reports whether the key was
/// taken, the composer's text and its selection.
fn press(
    text: &str,
    selection: Range<usize>,
    outdent: bool,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> (bool, String, Range<usize>) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.composer.text.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.set_selected_range(selection, cx);
        });
        let taken = workspace.indent_list_item(outdent, window, cx);
        let composer = workspace.composer.text.read(cx);
        (taken, composer.value().to_string(), composer.selected_range())
    })
}

#[gpui_kit::test]
fn tab_nests_a_list_item_and_shift_tab_lifts_it_with_the_caret_following(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(code_view, cx);
    let text = "- first\n- second";
    assert_eq!(
        press(text, 16..16, false, &workspace, cx),
        (true, "- first\n  - second".into(), 18..18)
    );
    assert_eq!(
        press("- first\n  - second", 18..18, true, &workspace, cx),
        (true, "- first\n- second".into(), 16..16)
    );
}

#[gpui_kit::test]
fn a_selection_over_several_items_moves_them_together(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(code_view, cx);
    assert_eq!(
        press("- a\n- b\n- c", 4..11, false, &workspace, cx),
        (true, "- a\n  - b\n  - c".into(), 4..15)
    );
}

#[gpui_kit::test]
fn a_lone_item_nests_and_shift_tab_at_the_left_edge_types_no_tab(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(code_view, cx);
    assert_eq!(
        press("- only", 6..6, false, &workspace, cx),
        (true, "  - only".into(), 8..8)
    );
    assert_eq!(
        press("- only", 6..6, true, &workspace, cx),
        (true, "- only".into(), 6..6)
    );
}

#[gpui_kit::test]
fn text_that_is_not_a_list_keeps_the_default_key(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(code_view, cx);
    assert_eq!(
        press("plain text", 10..10, false, &workspace, cx),
        (false, "plain text".into(), 10..10)
    );
    assert_eq!(
        press("```\n- a\n- b", 11..11, false, &workspace, cx),
        (false, "```\n- a\n- b".into(), 11..11),
        "inside a code fence"
    );
}

#[gpui_kit::test]
fn only_a_code_composer_nests_items(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(|_, _| View::NewCode, cx);
    assert!(
        press("- a\n- b", 7..7, false, &workspace, cx).0,
        "a new Code session nests"
    );
    workspace.update_in(cx, |workspace, _, _| workspace.view = View::Chat);
    assert_eq!(
        press("- a\n- b", 7..7, false, &workspace, cx),
        (false, "- a\n- b".into(), 7..7)
    );
}

/// Sends `key` as the platform sends a real key press, not through `simulate_keystrokes`, whose simulated IME types
/// Tab and Shift+Tab as text.
fn press_key(key: &'static str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let keystroke = Keystroke::parse(key).unwrap();
        let down = KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        };
        window.dispatch_event(down.to_platform_input(), cx);
        window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
    });
}

/// The real keys, through the app's key bindings: on a bare `-` (an empty item), Tab reaches the focused composer
/// and nests it, and Shift+Tab lifts it. Before the fix, Tab typed a tab character after the `-`.
#[gpui_kit::test]
fn the_tab_and_shift_tab_keys_nest_and_lift_a_bare_marker(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(code_view, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        window.activate_window();
        workspace.composer.text.update(cx, |state, cx| {
            state.set_value("- first\n-", window, cx);
            state.focus(window, cx);
            state.set_selected_range(9..9, cx);
        });
    });
    let text = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.update(cx, |workspace, cx| workspace.composer.text.read(cx).value().to_string())
    };
    press_key("tab", cx);
    assert_eq!(text(&workspace, cx), "- first\n  -");
    press_key("shift-tab", cx);
    assert_eq!(text(&workspace, cx), "- first\n-");
}

/// The real Tab key on a new, blank line under a nested item: the caret lands at that item's depth, before the
/// person types `-`, and a second Tab goes one level deeper.
#[gpui_kit::test]
fn tab_on_a_new_line_lands_at_the_depth_of_the_line_above(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(code_view, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        window.activate_window();
        workspace.composer.text.update(cx, |state, cx| {
            state.set_value("- a\n    - b\n", window, cx);
            state.focus(window, cx);
            state.set_selected_range(12..12, cx);
        });
    });
    let state = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let composer = workspace.composer.text.read(cx);
            (composer.value().to_string(), composer.cursor())
        })
    };
    press_key("tab", cx);
    assert_eq!(state(&workspace, cx), ("- a\n    - b\n    ".into(), 16));
    press_key("tab", cx);
    assert_eq!(state(&workspace, cx), ("- a\n    - b\n      ".into(), 18));
}
