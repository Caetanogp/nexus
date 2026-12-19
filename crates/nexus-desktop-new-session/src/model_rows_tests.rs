// Not `super::*`: that brings GPUI's `test` macro in over the standard one.
use super::{empty_text, heading_text, render_auto_any_row, render_more_models_row};
use crate::test_host::FakeHost;
use core::prelude::v1::test;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::code_picker::{Heading, Source};

#[test]
fn headings_name_their_group() {
    assert_eq!(heading_text(Heading::Auto), "Auto");
    assert_eq!(heading_text(Heading::Pinned), "Pinned");
    assert_eq!(heading_text(Heading::Source(Source::Plans)), Source::Plans.heading());
}

#[test]
fn the_empty_line_says_why() {
    assert_eq!(empty_text(true, true), "No model matches.", "a search wins");
    assert_eq!(empty_text(false, true), "Loading models…");
    assert_eq!(empty_text(false, false), "No agent is installed here.");
}

fn rows(host: &FakeHost, cx: &mut Context<FakeHost>) -> AnyElement {
    let palette = FakeHost::palette();
    div()
        .w(px(300.))
        .child(render_auto_any_row(host, palette, cx))
        .child(render_more_models_row(host, 4, palette, cx))
        .into_any_element()
}

#[gpui_kit::test]
fn the_rows_ask_the_host_and_more_models_browses(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| FakeHost::showing(rows));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let auto = cx.debug_bounds("launch-auto-any").expect("Auto · any agent").center();
    cx.simulate_click(auto, Modifiers::none());
    view.read_with(cx, |host, _| assert_eq!(host.any_agent, 1));

    cx.update(|window, cx| window.draw(cx).clear(cx));
    let more = cx.debug_bounds("launch-all-models").expect("More models").center();
    cx.simulate_mouse_move(more, None, Modifiers::none());
    view.read_with(cx, |host, _| {
        assert_eq!(host.cursor, 0, "the pointer never moves the cursor")
    });
    cx.simulate_click(more, Modifiers::none());
    view.read_with(cx, |host, _| assert_eq!(host.browsed, 1));
}
