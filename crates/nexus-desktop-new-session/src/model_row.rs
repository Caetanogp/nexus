//! One model row of the model panel: the maker's mark, the model's name, the agent that runs it, the digit that picks
//! a pinned row, and a check on the picked one. The window works out what the row shows ([`ModelRowLook`]); a click
//! asks it to [`ModelPanelHost::pick_panel_model`]. The row is the shared one (`model_panel_parts::model_row`), which
//! the side chat and the Assistant page draw too.

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::model_panel_parts::{RowParts, model_row};
use nexus_desktop_ui::palette::Palette;

use crate::form::{LaunchRow, PINNED_MAX, digit_badge};
use crate::host::ModelPanelHost;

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

/// The row at `ix` of the panel's rows.
pub fn render_model_row<H: ModelPanelHost>(
    host: &H,
    ix: usize,
    row: LaunchRow,
    look: ModelRowLook,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let parts = RowParts {
        name: look.name,
        runs_by: look.runs_by,
        mark: look.mark,
        badge: row_shortcut(ix, look.favorite).map(|shortcut| digit_badge(&shortcut, palette).into_any_element()),
        picked: look.picked,
        cursor: ix == host.picker_cursor(cx),
    };
    model_row(("launch-row", ix), parts, palette)
        .debug_selector(move || format!("launch-row-{ix}"))
        .on_mouse_move(cx.listener(move |this: &mut H, _: &MouseMoveEvent, _, cx| this.hover_panel_row(ix, cx)))
        .on_click(
            cx.listener(move |this: &mut H, _: &ClickEvent, window, cx| this.pick_panel_model(row.clone(), window, cx)),
        )
        .into_any_element()
}

#[cfg(test)]
#[path = "model_row_tests.rs"]
mod tests;
