//! The quiet link at the end of a note or a setup line ("Open System Settings ›"). The setup lines, the pages and the
//! voice pane draw it.

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::palette::Palette;

/// The link at the end of a note: its label is the action, and ` ›` says it goes somewhere. The caller adds the click.
pub fn link(id: impl Into<ElementId>, label: &str, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .text_color(palette.foreground)
        .cursor_pointer()
        .hover(|style| style.underline())
        .child(format!("{label} ›"))
}
