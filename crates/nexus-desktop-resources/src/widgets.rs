//! Small pieces the page's tabs share.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::{Div, FontWeight, div, px};
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::palette::Palette;

/// A tab with nothing to show: a 32 px icon, a title and a line, centred 64 px under the tabs.
pub fn empty_state(icon: Lucide, title: &'static str, detail: &'static str, palette: Palette) -> Div {
    v_flex()
        .debug_selector(move || format!("resources-empty-{title}"))
        .pt(px(64.))
        .items_center()
        .gap(px(8.))
        .child(glyph(icon, palette.faint).size(px(32.)))
        .child(
            div()
                .pt(px(4.))
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.foreground)
                .child(title),
        )
        .child(
            div()
                .max_w(px(420.))
                .text_center()
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(detail),
        )
}
