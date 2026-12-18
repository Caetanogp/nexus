//! A text field's frame, for GPUI Kit's `Input` and `Textarea` drawn with `appearance(false)`.

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::palette::Palette;

/// The frame around a text box: a hairline, 8 px of padding and 13 px text. The field inside draws its own caret.
pub fn field(palette: Palette) -> Div {
    div()
        .p(px(8.))
        // As the dialogs drew it. The radius scale says fields are 6 (`radius::CONTROL`); a design call moves both.
        .rounded(px(8.))
        .border_1()
        .border_color(palette.border)
        .text_size(px(13.))
}
