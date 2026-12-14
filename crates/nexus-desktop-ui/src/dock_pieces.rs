//! A session dock's small pieces: the queued messages' chips and header, the labelled action button, and the effort
//! chip in a composer's toolbar. The Code session's dock and the side chat draw them.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::i18n::tr;
use crate::palette::Palette;

/// A queued message's first words on one line, or "Image" when it has no text.
pub fn queue_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() { tr("Image").to_string() } else { line }
}

/// "Queued · 2", then when they go.
pub fn queued_header(count: usize, when: &'static str, palette: Palette) -> Div {
    h_flex()
        .gap(px(6.))
        .text_size(px(12.))
        .text_color(palette.muted)
        .child(crate::buttons::glyph(Lucide::ListOrdered, palette.faint))
        .child(tr("Queued · {count}").replace("{count}", &count.to_string()))
        .child(div().text_color(palette.faint).child(when))
}

/// A queued message's chip: its place in the queue and its first words. Its actions follow.
pub fn queued_chip(id: impl Into<ElementId>, ix: usize, text: &str, palette: Palette) -> Stateful<Div> {
    queued_chip_led(id, ix, text, None, palette)
}

/// A queued chip with `lead` before its number: the side chat's reorder grip (`queue_drag::grip`).
pub fn queued_chip_led(
    id: impl Into<ElementId>,
    ix: usize,
    text: &str,
    lead: Option<AnyElement>,
    palette: Palette,
) -> Stateful<Div> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = if line.is_empty() { tr("Image").to_string() } else { line };
    h_flex()
        .id(id)
        .w_full()
        .h(px(32.))
        .px(px(10.))
        .gap(px(8.))
        .rounded(px(10.))
        .border_1()
        .border_color(palette.border)
        .bg(palette.raised)
        .text_size(px(13.))
        .children(lead)
        .child(
            div()
                .flex_none()
                .font_family("Geist Mono")
                .text_size(px(11.5))
                .text_color(palette.faint)
                .child((ix + 1).to_string()),
        )
        .child(div().flex_1().min_w(px(0.)).truncate().child(line))
}

/// A labelled button with an optional icon before it, as the Nexus app's `head-action`; `primary` is its strong one.
pub fn action_button(
    id: impl Into<ElementId>,
    icon: Option<Lucide>,
    label: impl Into<SharedString>,
    primary: bool,
    palette: Palette,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    h_flex()
        .id(id)
        .flex_none()
        .gap(px(5.))
        .px(px(8.))
        .py(px(3.))
        .rounded(px(6.))
        .text_size(px(12.5))
        .cursor_pointer()
        .when(primary, |button| {
            button
                .bg(palette.primary)
                .text_color(palette.primary_foreground)
                .font_weight(FontWeight::MEDIUM)
                .hover(|style| style.opacity(0.9))
        })
        .when(!primary, |button| {
            button
                .text_color(palette.muted)
                .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
        })
        .when_some(icon, |button, icon| {
            button.child(Icon::new(icon).size(px(13.)).text_color(if primary {
                palette.primary_foreground
            } else {
                palette.muted
            }))
        })
        .child(label)
}

/// The effort after the model: its word alone, in the faint ink.
pub fn effort_chip(
    id: &'static str,
    label: SharedString,
    open: bool,
    compact: bool,
    icon: Lucide,
    palette: Palette,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(26.))
        .px(px(3.))
        .rounded(px(6.))
        .text_size(px(13.))
        .text_color(if open { palette.foreground } else { palette.faint })
        .cursor_pointer()
        .hover(|style| style.text_color(palette.foreground))
        .role(Role::Button)
        .aria_label(label.clone())
        .when(compact, |chip| {
            chip.w(px(28.)).justify_center().child(Icon::new(icon).size(px(13.)))
        })
        .when(!compact, |chip| {
            chip.child(div().max_w(px(160.)).truncate().child(label))
        })
}
