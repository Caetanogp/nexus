//! The kit's one link to `motion` for hover: a fill that fades in and out under the control's content, so a pointer
//! that crosses a list does not flash each row. When `motion` gives `.hover()` styles a fade of their own, change
//! this function and every kit control follows.

use gpui_kit::{ElementId, Hsla, IntoElement};

/// The fill under a hovered control, `color` with corners of `radius`. Put it first in a `.relative()` control, so
/// it paints under the label.
pub(super) fn hover_fill(id: impl Into<ElementId>, color: Hsla, radius: f32) -> impl IntoElement {
    crate::motion::hover_fill(id, color, radius)
}
