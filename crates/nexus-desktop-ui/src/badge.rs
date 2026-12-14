//! The app's small rounded tag. Moved from the pages crate's `ui.rs`, which re-exports it.

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::palette::Palette;

/// A small rounded tag: a role, a status.
pub fn badge(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .bg(palette.hover)
        .text_size(px(11.))
        .text_color(palette.muted)
        .child(text.into())
}
