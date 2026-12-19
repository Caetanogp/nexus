// Not `super::*`: that brings GPUI's `test` macro in over the standard one.
use super::{ModelRowLook, render_model_row, row_shortcut};
use crate::form::PINNED_MAX;
use crate::panel_state::PanelEvent;
use crate::test_host::FakeHost;
use core::prelude::v1::test;
use gpui_kit::prelude::*;
use gpui_kit::*;

#[test]
fn only_the_first_pinned_rows_take_a_digit() {
    assert_eq!(row_shortcut(0, true).as_deref(), Some("1"));
    assert_eq!(row_shortcut(PINNED_MAX - 1, true), Some(PINNED_MAX.to_string()));
    assert_eq!(row_shortcut(PINNED_MAX, true), None);
    assert_eq!(row_shortcut(0, false), None, "an unpinned row has none");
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
        .child(render_model_row(host, 0, look("Opus"), palette, cx))
        .child(render_model_row(host, 1, look("Sonnet"), palette, cx))
        .into_any_element()
}

#[gpui_kit::test]
fn the_pointer_never_moves_the_cursor_and_clicks_go_to_the_machine(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| FakeHost::showing(rows));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let second = cx.debug_bounds("launch-row-1").expect("the second row").center();
    cx.simulate_mouse_move(second, None, Modifiers::none());
    view.read_with(cx, |host, _| {
        assert_eq!(host.cursor, 0, "the pane stays on the shown row")
    });
    cx.simulate_click(second, Modifiers::none());
    for count in [1, 2] {
        cx.simulate_event(MouseDownEvent {
            position: second,
            button: MouseButton::Left,
            click_count: count,
            ..Default::default()
        });
        cx.simulate_event(MouseUpEvent {
            position: second,
            button: MouseButton::Left,
            click_count: count,
            ..Default::default()
        });
    }
    view.read_with(cx, |host, _| {
        assert_eq!(
            host.events,
            vec![PanelEvent::Click(1), PanelEvent::Click(1), PanelEvent::DoubleClick(1)]
        )
    });
}
