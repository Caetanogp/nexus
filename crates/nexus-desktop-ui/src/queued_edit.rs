//! Rewriting a queued message in the composer: its drawing (the "Editing" row, the note that the queue waits, the
//! edit's head and its Save pill). The edit itself is the app's `workspace/queued_edit.rs`.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::buttons::small_icon_button;
use crate::i18n::tr;
use crate::palette::Palette;

/// How far the other queued rows fade while one is rewritten: still readable, plainly at rest.
pub const RESTING_OPACITY: f32 = 0.5;

/// The row of the message being rewritten: an "Editing" tag and where the edit is. Its ✕ follows.
pub fn editing_row(id: impl Into<ElementId>, classic: bool, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .debug_selector(|| "queued-editing-row".into())
        .w_full()
        .h(px(32.))
        .px(px(4.))
        .gap(px(8.))
        .rounded(px(8.))
        .bg(palette.hover)
        .border_1()
        .border_color(palette.border)
        .text_size(px(13.5))
        .text_color(palette.faint)
        .child(
            h_flex()
                .flex_none()
                .h(px(20.))
                .px(px(8.))
                .gap(px(4.))
                .rounded_full()
                .border_1()
                .border_color(palette.border)
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.foreground)
                .child(Icon::new(Lucide::Pencil).size(px(11.)).text_color(palette.muted))
                .child(tr("Editing")),
        )
        .child(div().flex_1().min_w(px(0.)).truncate().child(if classic {
            tr("Editing below")
        } else {
            tr("Editing in the composer")
        }))
}

/// Under the tray's rows while one is rewritten: the queue waits.
pub fn hold_note(palette: Palette) -> AnyElement {
    h_flex()
        .px(px(6.))
        .pt(px(2.))
        .pb(px(4.))
        .gap(px(6.))
        .text_size(px(12.))
        .text_color(palette.muted)
        .child(Icon::new(Lucide::Pause).size(px(12.)).text_color(palette.faint))
        .child(tr("The queue waits while you edit"))
        .into_any_element()
}

/// A key's name in a hairline cap ("Esc").
fn keycap(key: &'static str, palette: Palette) -> Div {
    div()
        .flex_none()
        .px(px(5.))
        .rounded(px(4.))
        .border_1()
        .border_color(palette.border)
        .text_size(px(11.))
        .text_color(palette.muted)
        .child(key)
}

/// The head of a composer that holds a queued message's rewrite: what the box holds, and how to leave it. `id` names
/// the head (`{id}-head`) and its ✕ (`{id}-close`). `classic`: the box has no tray to say the queue waits.
pub fn edit_head(
    id: &'static str,
    classic: bool,
    palette: Palette,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let head: SharedString = format!("{id}-head").into();
    let selector = head.clone();
    h_flex()
        .id(ElementId::Name(head))
        .debug_selector(move || selector.to_string())
        .w_full()
        .pt(px(8.))
        .pl(px(14.))
        .pr(px(8.))
        .gap(px(8.))
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(
            h_flex()
                .flex_none()
                .gap(px(6.))
                .text_color(palette.muted)
                .font_weight(FontWeight::MEDIUM)
                .child(Icon::new(Lucide::Pencil).size(px(13.)).text_color(palette.muted))
                .child(tr("Editing a queued message")),
        )
        .when(classic, |head| head.child(tr("· the queue waits")))
        .child(div().flex_1())
        .child(keycap("Esc", palette))
        .child(tr("to cancel"))
        .child(
            small_icon_button(SharedString::from(format!("{id}-close")), Lucide::X, palette)
                .tooltip(|window, cx| Tooltip::new(tr("Cancel the edit")).build(window, cx))
                .on_click(close),
        )
        .into_any_element()
}

/// Save, filled: the one primary of a box that holds a queued message's rewrite. `id` is also its debug selector.
pub fn save_pill(
    id: &'static str,
    enabled: bool,
    saving: bool,
    palette: Palette,
    save: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .h(px(28.))
        .ml(px(4.))
        .pl(px(10.))
        .pr(px(12.))
        .gap(px(6.))
        .flex_none()
        .rounded_full()
        .bg(palette.primary)
        .text_color(palette.primary_foreground)
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .when(!enabled, |button| button.opacity(0.4))
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.opacity(0.88))
                .active(|style| style.opacity(0.72))
        })
        .tooltip(|window, cx| Tooltip::new(tr("Save the edit (Enter)")).build(window, cx))
        .child(
            Icon::new(Lucide::Check)
                .size(px(14.))
                .text_color(palette.primary_foreground),
        )
        .child(if saving { tr("Saving…") } else { tr("Save") })
        .on_click(save)
        .into_any_element()
}
