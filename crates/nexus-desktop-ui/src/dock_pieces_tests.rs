use super::{QUEUE_LINE, QUEUE_OPEN_EXTRA, queue_line, queue_opens, queue_text};
use crate::palette::{Palette, ThemeChoice};
// GPUI's prelude has a `test` attribute of its own; `#[gpui_kit::test]` expands to the standard one.
use core::prelude::v1::test;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

#[test]
fn only_a_message_with_words_opens() {
    assert!(queue_opens("run the tests"));
    assert!(queue_opens("  two\nlines "));
    assert!(!queue_opens(""));
    assert!(!queue_opens(" \n\t"));
}

const LONG: &str = "first line of a queued message\nsecond line\nthird line";

struct Row {
    open: bool,
    text: &'static str,
}

impl Render for Row {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::for_choice(ThemeChoice::Dark, WindowAppearance::Dark);
        v_flex()
            .w(px(240.))
            .text_size(px(13.))
            // In a row, as the queue's: the words take the row's width left over.
            .child(h_flex().w_full().items_start().child(queue_text(
                "text",
                queue_line(self.text),
                self.text,
                self.open,
                palette,
            )))
            .child(div().h(px(10.)).w_full().debug_selector(|| "below".into()))
    }
}

/// Draws the row, open or not, and returns where the part under it starts.
fn below(row: &Entity<Row>, open: bool, cx: &mut VisualTestContext) -> Pixels {
    row.update(cx, |row, cx| {
        row.open = open;
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds("below").unwrap().top()
}

#[gpui_kit::test]
fn closed_it_is_one_line_and_open_it_is_the_whole_message(cx: &mut TestAppContext) {
    // Reduced motion draws both ends without waiting on the clock.
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (row, cx) = cx.add_window_view(|_, _| Row {
        open: false,
        text: LONG,
    });
    let closed = below(&row, false, cx);
    let open = below(&row, true, cx);
    assert_eq!(open - closed, px(QUEUE_LINE * 2.), "three lines open, one closed");
    assert_eq!(below(&row, false, cx), closed, "it closes back to its line");
}

#[gpui_kit::test]
fn a_message_that_fits_its_line_does_not_grow(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (row, cx) = cx.add_window_view(|_, _| Row {
        open: false,
        text: "short",
    });
    let closed = below(&row, false, cx);
    assert_eq!(below(&row, true, cx), closed);
}

#[gpui_kit::test]
fn a_long_message_opens_to_its_cap_and_scrolls(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (row, cx) = cx.add_window_view(|_, _| Row {
        open: false,
        text: "a line\na line\na line\na line\na line\na line\na line\na line\na line\na line\na line\na line",
    });
    let closed = below(&row, false, cx);
    assert_eq!(below(&row, true, cx) - closed, px(QUEUE_OPEN_EXTRA));
}
