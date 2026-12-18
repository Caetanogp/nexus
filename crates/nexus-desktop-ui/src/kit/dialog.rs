//! A dialog's box and its head: the feedback dialog and the crash prompt.

use gpui_kit::component::h_flex;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::glass::FloatingGround as _;
use crate::palette::Palette;
use crate::tokens::GROUP_RADIUS;

/// A dialog's width, never more than 94% of the window.
pub const DIALOG_WIDTH: f32 = 460.;

/// A dialog's box: on the floating ground (`glass::FloatingGround`) in `pop`, with the popover shadow. It takes the
/// mouse down, so a press inside does not reach the scrim that closes it. Add the head and the body as children.
pub fn dialog(id: impl Into<ElementId>, palette: Palette) -> Stateful<Div> {
    v_flex()
        .id(id)
        .occlude()
        .w(px(DIALOG_WIDTH))
        .max_w(relative(0.94))
        .p(px(20.))
        .gap(px(12.))
        // 14, as the dialogs drew it: off the radius scale, which names 12 for a modal (`radius::MODAL`).
        .rounded(px(GROUP_RADIUS))
        .floating_ground(GROUP_RADIUS, palette.pop, false, &palette)
        .shadow(palette.pop_shadow(palette.border))
        .text_color(palette.foreground)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// A dialog's title, with its close button (`IconButton`, `IconSize::Medium`) at the end.
pub fn dialog_head(title: impl Into<SharedString>, close: impl IntoElement, palette: Palette) -> Div {
    h_flex()
        .child(
            div()
                .flex_1()
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.strong)
                .child(title.into()),
        )
        .child(close)
}
