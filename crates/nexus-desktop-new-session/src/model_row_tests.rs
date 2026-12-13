// Not `super::*`: that brings GPUI's `test` macro in over the standard one.
use super::{ModelRowLook, render_model_row, row_shortcut, row_tip};
use crate::form::{LaunchRow, PINNED_MAX};
use crate::test_host::FakeHost;
use core::prelude::v1::test;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::SessionAgent;

#[test]
fn the_tip_names_the_agent_that_runs_the_model() {
    assert_eq!(row_tip("Opus 5.5", Some("Claude Code")), "Opus 5.5 · Claude Code");
    assert_eq!(row_tip("Opus 5.5", None), "Opus 5.5");
}

#[test]
fn only_the_first_pinned_rows_take_a_digit() {
    assert_eq!(row_shortcut(0, true).as_deref(), Some("1"));
    assert_eq!(row_shortcut(PINNED_MAX - 1, true), Some(PINNED_MAX.to_string()));
    assert_eq!(row_shortcut(PINNED_MAX, true), None);
    assert_eq!(row_shortcut(0, false), None, "an unpinned row has none");
}

fn row() -> LaunchRow {
    LaunchRow {
        agent: SessionAgent::Nexus,
        model: Some("opus".into()),
    }
}

fn rows(host: &FakeHost, cx: &mut Context<FakeHost>) -> AnyElement {
    let look = |name: &str| ModelRowLook {
        name: name.into(),
        runs_by: None,
        mark: None,
        favorite: false,
        picked: false,
    };
    let palette = FakeHost::palette();
    div()
        .w(px(300.))
        .child(render_model_row(host, 0, row(), look("Opus"), palette, cx))
        .child(render_model_row(host, 1, row(), look("Sonnet"), palette, cx))
        .into_any_element()
}

#[gpui_kit::test]
fn a_row_takes_the_cursor_on_hover_and_a_click_picks_it(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| FakeHost::showing(rows));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let second = cx.debug_bounds("launch-row-1").expect("the second row").center();
    cx.simulate_mouse_move(second, None, Modifiers::none());
    view.read_with(cx, |host, _| assert_eq!(host.cursor, 1));
    cx.simulate_click(second, Modifiers::none());
    view.read_with(cx, |host, _| assert_eq!(host.picked_models, vec![row()]));
}
