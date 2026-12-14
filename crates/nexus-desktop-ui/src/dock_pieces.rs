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

/// A queued message's line height.
pub const QUEUE_LINE: f32 = 20.;
/// How many lines a queued message opens to under the pointer. The rest scrolls inside its row.
pub const QUEUE_OPEN_LINES: f32 = 8.;
/// How much taller than its one line an open queued message can be. A queue list's own cap grows by this while one
/// of its rows is open, so the open row is never clipped by the list.
pub const QUEUE_OPEN_EXTRA: f32 = QUEUE_LINE * (QUEUE_OPEN_LINES - 1.);

/// Whether a queued message opens to its whole text under the pointer: only one with words ("Image" has no more).
pub fn queue_opens(text: &str) -> bool {
    !text.trim().is_empty()
}

/// A queued row's words: `preview` on one line, or, `open`, the whole of `full` wrapped in place, as a stacked reply
/// opens. The height eases over `COLLAPSE` (`motion::reveal`); the line fades out as the whole text fades in. Up to
/// `QUEUE_OPEN_LINES` lines show; more scroll. Pad it to the row's line: the row keeps its other parts on that line.
pub fn queue_text(
    id: impl Into<ElementId>,
    preview: impl Into<SharedString>,
    full: &str,
    open: bool,
    palette: Palette,
) -> Stateful<Div> {
    let preview: SharedString = preview.into();
    let line = div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .truncate()
        .debug_selector(|| "queue-text-line".into())
        .child(preview);
    let whole = open.then(|| {
        div()
            .id("queue-text-whole")
            .w_full()
            .max_h(px(QUEUE_LINE * QUEUE_OPEN_LINES))
            .overflow_y_scroll()
            .text_color(palette.foreground)
            .child(full.trim().to_string())
            .into_any_element()
    });
    // The line is placed against an inner box, not this one: an absolute child ignores its parent's padding, and the
    // caller pads this box to center the words on its row's line.
    div().id(id).flex_1().min_w(px(0.)).line_height(px(QUEUE_LINE)).child(
        div()
            .relative()
            .w_full()
            .min_h(px(QUEUE_LINE))
            .child(crate::motion::fade_to(
                line,
                "queue-text-line",
                if open { 0. } else { 1. },
            ))
            .child(crate::motion::reveal("queue-text-open", open, whole)),
    )
}

/// A queued row's actions after its words, `height` tall: they keep the row's first line however far its words open.
pub fn queue_actions(height: f32) -> Div {
    h_flex().flex_none().h(px(height)).gap(px(8.))
}

/// A queued message's chip: its place in the queue and its first words. Its actions follow.
pub fn queued_chip(id: impl Into<ElementId>, ix: usize, text: &str, palette: Palette) -> Stateful<Div> {
    queued_chip_led(id, ix, text, None, false, palette)
}

/// A queued chip's line inside its hairline: its actions go in `queue_actions(QUEUED_CHIP_LINE)`.
pub const QUEUED_CHIP_LINE: f32 = 30.;

/// A queued chip with `lead` before its number: the side chat's reorder grip (`queue_drag::grip`). `open`: its whole
/// message shows (`queue_text`).
pub fn queued_chip_led(
    id: impl Into<ElementId>,
    ix: usize,
    text: &str,
    lead: Option<AnyElement>,
    open: bool,
    palette: Palette,
) -> Stateful<Div> {
    let slot = || h_flex().flex_none().h(px(QUEUED_CHIP_LINE));
    let pad = (QUEUED_CHIP_LINE - QUEUE_LINE) / 2.;
    h_flex()
        .id(id)
        .w_full()
        .min_h(px(QUEUED_CHIP_LINE + 2.))
        .items_start()
        .px(px(10.))
        .gap(px(8.))
        .rounded(px(10.))
        .border_1()
        .border_color(palette.border)
        .bg(palette.raised)
        .text_size(px(13.))
        .children(lead.map(|lead| slot().child(lead)))
        .child(
            slot()
                .font_family("Geist Mono")
                .text_size(px(11.5))
                .text_color(palette.faint)
                .child((ix + 1).to_string()),
        )
        .child(queue_text("queued-chip-text", queue_line(text), text, open, palette).py(px(pad)))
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

#[cfg(test)]
#[path = "dock_pieces_tests.rs"]
mod tests;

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
