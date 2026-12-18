//! The model panel's parts, with no window behind them: a model row, a row that can't be picked with its reason, and
//! the right pane's sections of segments (Reasoning, Speed, Permissions). New session's panel
//! (`nexus_desktop_new_session::model_row`, `model_detail`), the side chat's and the Assistant page's model menus
//! draw the same parts, so a model looks the same wherever a person picks one. The caller adds the clicks.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::menu::menu_item_hover;
use crate::palette::Palette;
use crate::tooltip;

/// How dim a row that can't be picked is, beside the rows that can.
pub const DIM: f32 = 0.6;

/// What a model row shows.
pub struct RowParts {
    /// The model's name.
    pub name: String,
    /// The agent that runs it, or a quiet note, after the name.
    pub runs_by: Option<String>,
    /// The maker's mark.
    pub mark: Option<AnyElement>,
    /// The digit that picks a pinned row.
    pub badge: Option<AnyElement>,
    /// The model the session runs, or the one the next session or message will.
    pub picked: bool,
    /// The panel's cursor is on it: the row the right pane shows. Hover never sets it.
    pub cursor: bool,
}

/// A model row: the mark, the name, the agent or note, the digit, and a check on the picked one. The name shows its
/// whole text on hover only when it is cut short (`tooltip::truncated`).
pub fn model_row(id: impl Into<ElementId>, parts: RowParts, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .flex_none()
        .w_full()
        .h(px(28.))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_size(px(13.))
        // The shown row has the selected fill; the pointer only lightens the others, and never moves the cursor.
        .when(parts.cursor, |item| item.bg(palette.menu_hover))
        .when(!parts.cursor, |item| item.hover(|style| style.bg(palette.hover)))
        .children(parts.mark)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .child(tooltip::truncated("model-row-name", parts.name)),
        )
        .when_some(parts.runs_by, |item, agent| {
            item.child(
                div()
                    .flex_none()
                    .text_size(px(11.5))
                    .text_color(palette.faint)
                    .child(agent),
            )
        })
        .children(parts.badge)
        .child(div().w(px(14.)).flex_none().when(parts.picked, |slot| {
            slot.child(Icon::new(Lucide::Check).size(px(13.)).text_color(palette.foreground))
        }))
}

/// A row that can't be picked: its mark and name, dim, and its reason on the next line. The arrows never land on it.
pub fn unavailable_row(
    id: impl Into<ElementId>,
    mark: Option<AnyElement>,
    name: String,
    reason: AnyElement,
    palette: Palette,
) -> Stateful<Div> {
    v_flex()
        .id(id)
        .flex_none()
        .px(px(8.))
        .py(px(4.))
        .gap(px(2.))
        .text_size(px(13.))
        .child(
            h_flex()
                .gap(px(8.))
                .text_color(palette.muted)
                .when_some(mark, |row, mark| row.child(div().flex_none().opacity(DIM).child(mark)))
                .child(div().flex_1().min_w(px(0.)).truncate().child(name)),
        )
        .child(div().pl(px(21.)).child(reason))
}

/// The reason under a row that can't be picked, quiet.
pub fn reason_line(text: impl Into<SharedString>, palette: Palette) -> AnyElement {
    div()
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(text.into())
        .into_any_element()
}

/// A section's name in the right pane: "Reasoning", "Speed", "Permissions".
pub fn section(name: &'static str, palette: Palette) -> Div {
    div().text_size(px(11.5)).text_color(palette.faint).child(name)
}

/// One choice of a section, on its track.
pub fn segment(id: SharedString, content: AnyElement, on: bool, palette: Palette) -> Stateful<Div> {
    let selector = id.to_string();
    h_flex()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex_1()
        .min_w(px(0.))
        .h(px(26.))
        .px(px(8.))
        .justify_center()
        .rounded(px(6.))
        .text_size(px(12.5))
        .when(on, |button| button.bg(palette.selected).text_color(palette.foreground))
        .when(!on, |button| button.text_color(palette.muted))
        .cursor_pointer()
        .when(!on, |button| button.hover(|style| menu_item_hover(style, palette)))
        .child(content)
}

/// The track a section's segments sit on.
pub fn track(palette: Palette) -> Div {
    h_flex().p(px(2.)).gap(px(2.)).rounded(px(8.)).bg(palette.hover)
}

/// The reasoning levels a section lists: Default first, then the model's own, each with its segment's id.
pub fn reasoning_choices<E: Copy>(
    prefix: &str,
    efforts: &[(E, &'static str)],
    id: impl Fn(E) -> &'static str,
) -> Vec<(SharedString, Option<E>, &'static str)> {
    std::iter::once((SharedString::from(format!("{prefix}-default")), None, "Default"))
        .chain(efforts.iter().map(|&(effort, name)| {
            (
                SharedString::from(format!("{prefix}-{}", id(effort))),
                Some(effort),
                name,
            )
        }))
        .collect()
}

#[cfg(test)]
#[path = "model_panel_parts_tests.rs"]
mod tests;
