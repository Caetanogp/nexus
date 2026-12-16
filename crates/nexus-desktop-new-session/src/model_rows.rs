//! The model panel's list items that are not a model or an agent: the headings, the empty line, the pinned note, the
//! gap, "Auto · any agent" and "More models". The window draws the model and agent rows.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::code_picker::Heading;
use nexus_desktop_ui::menu::menu_item_hover;
use nexus_desktop_ui::palette::Palette;

use crate::form::digit_badge;
use crate::host::NewSessionHost;

/// A heading's words.
pub fn heading_text(heading: Heading) -> &'static str {
    match heading {
        Heading::Auto => "Auto",
        Heading::Pinned => "Pinned",
        Heading::Source(source) => source.heading(),
    }
}

/// A heading over a group of rows.
pub fn render_heading(heading: Heading, palette: Palette) -> AnyElement {
    div()
        .flex_none()
        .w_full()
        .px(px(8.))
        .pt(px(8.))
        .pb(px(4.))
        .text_size(px(11.5))
        .text_color(palette.faint)
        .child(heading_text(heading))
        .into_any_element()
}

/// Why the list is empty: a search found nothing, Gateway's models are still read, or no agent is installed here.
pub fn empty_text(searching: bool, plain: bool) -> &'static str {
    if searching {
        "No model matches."
    } else if plain {
        "Loading models…"
    } else {
        "No agent is installed here."
    }
}

/// The empty list's line.
pub fn render_empty(searching: bool, plain: bool, palette: Palette) -> AnyElement {
    div()
        .w_full()
        .px(px(12.))
        .py(px(28.))
        .text_center()
        .text_size(px(13.))
        .text_color(palette.muted)
        .child(empty_text(searching, plain))
        .into_any_element()
}

/// The note under Pinned while nothing is pinned.
pub fn render_pinned_note(palette: Palette) -> AnyElement {
    div()
        .w_full()
        .px(px(8.))
        .pb(px(6.))
        .text_size(px(12.))
        .text_color(palette.faint)
        .child("Pin a model to keep it here, with a digit to pick it.")
        .into_any_element()
}

/// The space between two groups.
pub fn render_gap() -> AnyElement {
    div().flex_none().h(px(6.)).into_any_element()
}

/// "Auto · any agent": one row above the agents, for a new session with two or more agents Auto routes. Checked when
/// the form runs on it.
pub fn render_auto_any_row<H: NewSessionHost>(host: &H, palette: Palette, cx: &mut Context<H>) -> AnyElement {
    let picked = host.form().auto_any;
    h_flex()
        .id("launch-auto-any")
        .debug_selector(|| "launch-auto-any".into())
        .flex_none()
        .w_full()
        .h(px(28.))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_size(px(13.))
        .hover(|style| menu_item_hover(style, palette))
        .on_click(cx.listener(|this: &mut H, _: &ClickEvent, window, cx| this.pick_any_agent(window, cx)))
        .child(Icon::new(Lucide::Sparkles).size(px(13.)).text_color(palette.icon))
        .child(div().flex_1().min_w(px(0.)).truncate().child("Auto · any agent"))
        .child(digit_badge("0", palette))
        .child(div().w(px(14.)).flex_none().when(picked, |slot| {
            slot.child(Icon::new(Lucide::Check).size(px(13.)).text_color(palette.foreground))
        }))
        .into_any_element()
}

/// "More models", the calm panel's foot, after its `rows`: the cursor is on it and a click browses every model.
pub fn render_more_models_row<H: NewSessionHost>(
    host: &H,
    rows: usize,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let cursor = host.picker_cursor(cx) == rows;
    h_flex()
        .id("launch-all-models")
        .debug_selector(|| "launch-all-models".into())
        .flex_none()
        .w_full()
        .h(px(28.))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_size(px(13.))
        .text_color(palette.muted)
        .when(cursor, |item| item.bg(palette.menu_hover))
        .on_mouse_move(cx.listener(move |this: &mut H, _: &MouseMoveEvent, _, cx| this.hover_panel_row(rows, cx)))
        .on_click(cx.listener(|this: &mut H, _: &ClickEvent, _, cx| this.browse_all_models(cx)))
        .child(Icon::new(Lucide::LayoutGrid).size(px(13.)).text_color(palette.icon))
        .child(div().flex_1().child("More models"))
        .child(Icon::new(Lucide::ChevronRight).size(px(13.)).text_color(palette.faint))
        .into_any_element()
}

#[cfg(test)]
#[path = "model_rows_tests.rs"]
mod tests;
