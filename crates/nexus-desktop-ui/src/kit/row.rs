//! A list row: the sidebar's places and the rows drawn like them.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{DISABLED, PRESSED, fade, focusable};
use crate::palette::Palette;
use crate::tokens::{ROW_HEIGHT, radius};

/// A row of a list, `ROW_HEIGHT` tall: `secondary` text that turns `foreground` under the pointer, a fill that fades in
/// under it, and the `selected` fill when it is the picked one. Add its icon and label as children.
pub struct Row {
    id: ElementId,
    selected: bool,
    disabled: bool,
    tab_stop: bool,
}

impl Row {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Row {
            id: id.into(),
            selected: false,
            disabled: false,
            tab_stop: false,
        }
    }

    /// Whether this row is the picked one: filled, and no hover fill over it.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Whether the row is off: faded, with no pointer, hover or press.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Whether Tab stops on the row, with the focus ring drawn inside it. Off by default: a list usually moves its
    /// focus with the arrow keys, and a stop on every row makes Tab slow.
    pub fn tab_stop(mut self, tab_stop: bool) -> Self {
        self.tab_stop = tab_stop;
        self
    }

    pub fn render(self, palette: Palette) -> Stateful<Div> {
        let row = h_flex()
            .id(self.id)
            .h(px(ROW_HEIGHT))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(radius::CONTROL))
            .relative()
            .when(self.selected, |row| {
                row.bg(palette.selected).text_color(palette.foreground)
            })
            .when(!self.selected, |row| row.text_color(palette.secondary));
        if self.disabled {
            return row.opacity(DISABLED);
        }
        row.when(self.tab_stop, |row| focusable(row, palette, true))
            .cursor_pointer()
            // The fill fades under the pointer; a selected row is filled already.
            .when(!self.selected, |row| {
                row.child(fade::hover_fill("hover", palette.hover, radius::CONTROL))
            })
            // Hover is set on every row, selected or not: left off a selected row, it kept the last hover's bright
            // text once the row lost its selection.
            .hover(move |style| style.text_color(palette.foreground))
            .active(|style| style.opacity(PRESSED))
    }
}
