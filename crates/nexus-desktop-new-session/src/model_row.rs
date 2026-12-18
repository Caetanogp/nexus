//! One model row of the model panel: the maker's mark, the model's name, the agent that runs it, the digit that picks
//! a pinned row, and a check on the picked one. The window works out what the row shows ([`ModelRowLook`]); a click
//! goes to [`ModelPanelHost::panel_event`], and the pointer only lightens the row.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tooltip;

use crate::form::{PINNED_MAX, digit_badge};
use crate::host::ModelPanelHost;
use crate::panel_state::PanelEvent;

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

/// The digit that picks the row at `ix`: pinned rows list only with an empty search, where the bare digit picks
/// (Mod+digit does too). Only the first [`PINNED_MAX`] have one.
pub fn row_shortcut(ix: usize, favorite: bool) -> Option<String> {
    favorite
        .then_some(ix)
        .filter(|ix| *ix < PINNED_MAX)
        .map(|ix| (ix + 1).to_string())
}

/// A click on the place at `ix`: a second click in a row is a double click.
pub fn row_click(ix: usize, event: &ClickEvent) -> PanelEvent {
    if event.click_count() >= 2 {
        PanelEvent::DoubleClick(ix)
    } else {
        PanelEvent::Click(ix)
    }
}

/// The row at `ix` of the panel's rows.
pub fn render_model_row<H: ModelPanelHost>(
    host: &H,
    ix: usize,
    look: ModelRowLook,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let cursor = ix == host.picker_cursor(cx);
    let shortcut = row_shortcut(ix, look.favorite);
    h_flex()
        .id(("launch-row", ix))
        .debug_selector(move || format!("launch-row-{ix}"))
        .flex_none()
        .w_full()
        .h(px(28.))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_size(px(13.))
        // The shown row has the selected fill; the pointer only lightens the row under it (`panel_state.rs`).
        .when(cursor, |item| item.bg(palette.menu_hover))
        .when(!cursor, |item| item.hover(|style| style.bg(palette.hover)))
        .on_click(cx.listener(move |this: &mut H, event: &ClickEvent, window, cx| {
            this.panel_event(row_click(ix, event), window, cx)
        }))
        .children(look.mark)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .child(tooltip::truncated(("launch-row-name", ix), look.name)),
        )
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
