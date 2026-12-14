//! One model row of the model panel: the maker's mark, the model's name, the agent that runs it, the digit that picks
//! a pinned row, and a check on the picked one. The window works out what the row shows ([`ModelRowLook`]); a click
//! asks it to [`NewSessionHost::pick_panel_model`].

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::palette::Palette;

use crate::form::{LaunchRow, PINNED_MAX, digit_badge};
use crate::host::NewSessionHost;

/// What a model row shows, as the window works it out.
pub struct ModelRowLook {
    /// The model's name.
    pub name: String,
    /// The agent that runs it, when the row is a plan's or an agent's.
    pub runs_by: Option<String>,
    /// The maker's mark.
    pub mark: Option<AnyElement>,
    /// The row is pinned.
    pub favorite: bool,
    /// The model the session runs, or the one the new session will.
    pub picked: bool,
}

/// The row's hover: its name, and the agent that runs it.
pub fn row_tip(name: &str, runs_by: Option<&str>) -> String {
    match runs_by {
        Some(agent) => format!("{name} · {agent}"),
        None => name.to_owned(),
    }
}

/// The digit that picks the row at `ix`: pinned rows list only with an empty search, where the bare digit picks
/// (Mod+digit does too). Only the first [`PINNED_MAX`] have one.
pub fn row_shortcut(ix: usize, favorite: bool) -> Option<String> {
    favorite
        .then_some(ix)
        .filter(|ix| *ix < PINNED_MAX)
        .map(|ix| (ix + 1).to_string())
}

/// The row at `ix` of the panel's rows.
pub fn render_model_row<H: NewSessionHost>(
    host: &H,
    ix: usize,
    row: LaunchRow,
    look: ModelRowLook,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let cursor = ix == host.picker_cursor(cx);
    let shortcut = row_shortcut(ix, look.favorite);
    let tip = SharedString::from(row_tip(&look.name, look.runs_by.as_deref()));
    h_flex()
        .id(("launch-row", ix))
        .debug_selector(move || format!("launch-row-{ix}"))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .flex_none()
        .w_full()
        .h(px(28.))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_size(px(13.))
        .when(cursor, |item| item.bg(palette.menu_hover))
        .on_mouse_move(cx.listener(move |this: &mut H, _: &MouseMoveEvent, _, cx| this.hover_panel_row(ix, cx)))
        .on_click(
            cx.listener(move |this: &mut H, _: &ClickEvent, window, cx| this.pick_panel_model(row.clone(), window, cx)),
        )
        .children(look.mark)
        .child(div().flex_1().min_w(px(0.)).truncate().child(look.name))
        .when_some(look.runs_by, |item, agent| {
            item.child(
                div()
                    .flex_none()
                    .text_size(px(11.5))
                    .text_color(palette.faint)
                    .child(agent),
            )
        })
        .when_some(shortcut, |item, shortcut| item.child(digit_badge(&shortcut, palette)))
        .child(div().w(px(14.)).flex_none().when(look.picked, |slot| {
            slot.child(Icon::new(Lucide::Check).size(px(13.)).text_color(palette.foreground))
        }))
        .into_any_element()
}

#[cfg(test)]
#[path = "model_row_tests.rs"]
mod tests;
