//! The prompt stash's drawing pieces: the strip's button with the count, and one row of its menu. A session's composer
//! and a bot's draw them; each keeps its own stash calls (`workspace/stash.rs`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::menu::menu_item_hover;
use crate::palette::Palette;

/// The stash button (`.wb-stash-button`): the attach button's look with the count beside the icon. `tooltip` rests
/// while the menu is open. The caller adds the click.
pub fn stash_button(
    id: impl Into<ElementId>,
    count: usize,
    disabled: bool,
    tooltip: Option<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(28.))
        .flex_none()
        .px(px(6.))
        .gap(px(3.))
        .rounded_full()
        .items_center()
        .border_1()
        .border_color(palette.border)
        .text_color(palette.icon)
        .when(disabled, |button| button.opacity(0.5))
        .when(!disabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
        })
        .when_some(tooltip, |button, tooltip| {
            button.tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        })
        .child(Icon::new(Lucide::Bookmark).size(px(15.)))
        .child(div().text_size(px(12.)).child(count.to_string()))
}

/// What one stashed draft's row shows.
pub struct StashRowLook {
    pub snippet: String,
    /// "+2 img", for a draft with text and images.
    pub extra: Option<String>,
    pub ago: String,
    /// Up and Down's row: its delete shows without a hover.
    pub active: bool,
}

/// Row `ix` of the stash menu. A click on it brings the draft back (`pick`); its ✕ deletes it (`delete`).
pub fn stash_row(
    ix: usize,
    look: StashRowLook,
    pick: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    delete: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    palette: Palette,
) -> Stateful<Div> {
    let on = look.active;
    // No tooltip: a draft can be a whole prompt, and a click brings it back to read.
    h_flex()
        .id(("stash-entry", ix))
        .group("stash-entry")
        .h(px(30.))
        .flex_none()
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(8.))
        .when(on, |row| row.bg(palette.menu_hover))
        .cursor_pointer()
        .hover(|style| menu_item_hover(style, palette))
        .on_click(pick)
        .child(div().flex_1().min_w(px(0.)).truncate().child(look.snippet))
        .when_some(look.extra, |row, extra| {
            row.child(div().text_size(px(12.)).text_color(palette.muted).child(extra))
        })
        .child(div().text_size(px(12.)).text_color(palette.muted).child(look.ago))
        .child(
            div()
                .id(("stash-delete", ix))
                .p(px(2.))
                .rounded(px(4.))
                .text_color(palette.muted)
                // Shown on hover or on the active row, as the Nexus app's.
                .when(!on, |delete| {
                    delete.invisible().group_hover("stash-entry", |s| s.visible())
                })
                .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
                .tooltip(|window, cx| Tooltip::new("Delete this stashed draft").build(window, cx))
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    delete(event, window, cx);
                })
                .child(Icon::new(Lucide::X).size(px(12.))),
        )
}
