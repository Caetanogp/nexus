//! Small pieces the page's tabs share: the empty state, and the toolbar's filter, find field and sort pill, so the
//! Sessions and Disk lists draw the same row.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Div, Entity, FontWeight, SharedString, Stateful, div, px};
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tokens::radius;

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

/// The filter's segments in one pill.
pub fn segments(palette: Palette, segments: impl IntoIterator<Item = impl IntoElement>) -> Div {
    h_flex()
        .p(px(2.))
        .gap(px(2.))
        .border_1()
        .border_color(palette.border)
        .rounded_full()
        .children(segments)
}

/// One filter segment: its label and a faint count; the picked one is filled. No count draws the label alone, as
/// before the list is read. The caller adds the click.
pub fn segment(id: String, label: &'static str, count: Option<usize>, on: bool, palette: Palette) -> Stateful<Div> {
    let selector = id.clone();
    h_flex()
        .id(SharedString::from(id))
        .debug_selector(move || selector.clone())
        .h(px(26.))
        .px(px(12.))
        .gap(px(6.))
        .rounded_full()
        .text_size(px(12.5))
        .cursor_pointer()
        .text_color(if on { palette.foreground } else { palette.muted })
        .when(on, |segment| {
            segment.bg(palette.selected).font_weight(FontWeight::MEDIUM)
        })
        .when(!on, |segment| {
            segment.hover(|style| style.text_color(palette.foreground))
        })
        .child(label)
        .when_some(count, |segment, n| {
            segment.child(
                div()
                    .text_color(palette.faint)
                    .font_weight(FontWeight::NORMAL)
                    .child(n.to_string()),
            )
        })
}

/// The 200 px find field with its search glyph. `clear` is the ✕ at its right end, drawn only while it holds text.
pub fn find_field(
    selector: &'static str,
    find: &Entity<InputState>,
    clear: Option<Stateful<Div>>,
    palette: Palette,
) -> Div {
    h_flex()
        .debug_selector(move || selector.into())
        .h(px(30.))
        .w(px(200.))
        .px(px(10.))
        .gap(px(6.))
        .border_1()
        .border_color(palette.border)
        .rounded(px(radius::CONTROL))
        .text_size(px(12.5))
        .child(glyph(Lucide::Search, palette.icon))
        .child(div().flex_1().min_w(px(0.)).child(Input::new(find).appearance(false)))
        .when_some(clear, |field, clear| field.child(clear))
}

/// The ✕ that empties a find field. The caller adds the click.
pub fn clear_button(id: &'static str, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .flex_none()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .child(glyph(Lucide::X, palette.icon).size(px(12.)))
}

/// The 30 px "Sort: …" pill. The caller adds the menu trigger and the menu.
pub fn sort_pill(id: &'static str, label: &str, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .h(px(30.))
        .px(px(10.))
        .gap(px(6.))
        .border_1()
        .border_color(palette.border)
        .rounded_full()
        .text_size(px(12.5))
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .child(format!("Sort: {label}"))
        .child(glyph(Lucide::ChevronDown, palette.icon))
}
