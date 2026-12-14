//! The jump-to-latest button keeps its ground when hovered: glass on a see-through window, solid on an opaque one.
use super::jump_circle;
use crate::frost::Transparency;
use crate::palette::Palette;
use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, Modifiers, Render, TestAppContext, Window, div, px};

struct Jump {
    palette: Palette,
}

impl Render for Jump {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .p(px(20.))
            .child(jump_circle("jump-test", self.palette).debug_selector(|| "jump".into()))
    }
}

/// Draws the button, hovers it, and says whether glass lies under it before and after the hover.
fn glass_before_and_after_hover(cx: &mut TestAppContext, palette: Palette) -> (bool, bool) {
    let (_, cx) = cx.add_window_view(|_, _| Jump { palette });
    cx.run_until_parked();
    let jump = cx.debug_bounds("jump").expect("the button is drawn");
    let before = cx.debug_bounds("floating-glass").is_some();
    cx.simulate_mouse_move(jump.center(), None, Modifiers::none());
    cx.run_until_parked();
    let after = cx.debug_bounds("floating-glass");
    if let Some(glass) = after {
        assert_eq!(glass, jump, "the glass covers the whole button, border included");
    }
    let tint = cx
        .debug_bounds("jump-hover-tint")
        .expect("the hover tint is its own layer");
    assert!(
        jump.contains(&tint.center()),
        "the tint lies on the button: {tint:?} in {jump:?}"
    );
    (before, after.is_some())
}

#[gpui_kit::test]
fn the_jump_button_keeps_its_glass_when_hovered(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for dark in [false, true] {
        for level in [Transparency::Frost, Transparency::Glass] {
            let palette = Palette::solid_for(dark).frosted(level);
            assert_eq!(
                glass_before_and_after_hover(cx, palette),
                (true, true),
                "{level:?}: the button lies on glass at rest and on hover"
            );
        }
        assert_eq!(
            glass_before_and_after_hover(cx, Palette::solid_for(dark)),
            (false, false),
            "an opaque window blurs nothing"
        );
    }
}
