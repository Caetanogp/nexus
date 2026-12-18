use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Modifiers, Render, TestAppContext, Window, div, px};

use super::{Button, Variant};
use crate::palette::Palette;

/// Two buttons that count their clicks: one on, one off.
struct Probe {
    clicks: Rc<Cell<[u32; 2]>>,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::nexus(false);
        let button = |index: usize, disabled: bool| {
            let clicks = self.clicks.clone();
            let id = if disabled { "off" } else { "on" };
            Button::new(id, Variant::Primary, id)
                .disabled(disabled)
                .on_click(move |_, _, _| {
                    let mut counts = clicks.get();
                    counts[index] += 1;
                    clicks.set(counts);
                })
                .render(palette)
                .debug_selector(move || id.into())
        };
        div().flex().gap(px(8.)).child(button(0, false)).child(button(1, true))
    }
}

#[gpui_kit::test]
fn a_disabled_button_takes_no_click(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let clicks = Rc::new(Cell::new([0, 0]));
    let shared = clicks.clone();
    let (_, cx) = cx.add_window_view(move |_, _| Probe { clicks: shared });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    for selector in ["on", "off"] {
        let bounds = cx.debug_bounds(selector).expect("the button is drawn");
        cx.simulate_click(bounds.center(), Modifiers::none());
    }
    assert_eq!(clicks.get(), [1, 0]);
}
