//! Where an element painted, read back after the frame: a press outside a floating box closes it, a toolbar stays
//! inside its pane.

use gpui_kit::*;
use std::{cell::Cell, rc::Rc};

/// An element's painted bounds, set by [`bounds_probe`] each frame it draws.
pub type BoundsCell = Rc<Cell<Option<Bounds<Pixels>>>>;

/// Canvas reports the painted bounds without adding a second layout participant.
pub fn bounds_probe(cell: BoundsCell) -> impl IntoElement {
    canvas(move |bounds, _, _| cell.set(Some(bounds)), |_, _, _, _| {})
        .absolute()
        .inset_0()
        .size_full()
}
