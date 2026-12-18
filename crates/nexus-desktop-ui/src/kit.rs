//! Nexus's styled controls: a button, an icon button, a list row, a dialog and a text field's frame. Each one takes
//! its sizes from `tokens` and its colours from `palette`, and has its hover, press, keyboard focus and disabled
//! looks built in. A screen names the control and its variant and does not draw those states again.
//!
//! The builders follow GPUI Kit's headless controls (`gpui-base`): `disabled` and `selected` are states of the
//! control, and the app adds what the control does. `render(palette)` gives back the element, so a caller can still
//! add a tooltip (`tooltip::Tip`), a debug selector or a handler of its own.
//!
//! `buttons.rs` keeps its functions for the call sites that use them; they draw through this module.

mod button;
mod dialog;
mod fade;
mod field;
mod row;

pub use button::{Button, IconButton, IconSize, Variant};
pub use dialog::{DIALOG_WIDTH, dialog, dialog_head};
pub use field::field;
pub use row::Row;

use gpui_kit::prelude::*;
use gpui_kit::{BoxShadow, Div, Stateful, point, px};

use crate::palette::Palette;

/// A pressed control's opacity: the dip that shows the press landed. A disabled control has no pressed state.
pub const PRESSED: f32 = 0.8;

/// A disabled control's opacity: drawn, but it takes no pointer, no press and no keyboard focus.
pub const DISABLED: f32 = 0.5;

/// The keyboard focus ring: 2 px (`tokens::FOCUS_RING`) of `muted` outside the box, with no blur. A shadow, so the
/// control's layout does not move. `inside` draws it inside the box, for a row that a card or a list clips.
pub fn focus_ring(palette: Palette, inside: bool) -> BoxShadow {
    BoxShadow {
        color: palette.muted,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(crate::tokens::FOCUS_RING),
        inset: inside,
    }
}

/// A control that Tab reaches, with [`focus_ring`] while it has keyboard focus. GPUI turns Enter and Space on a
/// focused element into a click.
pub fn focusable(control: Stateful<Div>, palette: Palette, inside: bool) -> Stateful<Div> {
    control
        .tab_index(0)
        .focus_visible(move |style| style.shadow(vec![focus_ring(palette, inside)]))
}

#[cfg(test)]
#[path = "kit_tests.rs"]
mod tests;
