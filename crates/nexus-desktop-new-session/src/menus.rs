//! Where New session's menus open and how big the model panel is: under or over their chip in the where line, or
//! under the composer's box. `menu_side.rs` picks the side from the last frame's measures.

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::menu_side::{self, Side};

/// The model panel's size; its list scrolls inside it.
pub const LAUNCH_BODY: f32 = 352.;

/// The model panel's full width.
pub const PANEL_WIDTH: f32 = 572.;

/// How far the model panel keeps from the window's edges (`snap_to_window_with_margin`).
pub const PANEL_MARGIN: f32 = 8.;

/// The model panel's width in a window `window` wide: its full width, or the window's less its margins, so its right
/// pane never runs off a narrow window such as the Ask Nexus panel. Before the first frame (`0`), its full width.
pub fn model_panel_width(window: f32) -> f32 {
    if window <= 0. {
        return PANEL_WIDTH;
    }
    PANEL_WIDTH.min(window - 2. * PANEL_MARGIN)
}

/// How far a menu under its chip drops as it opens (`motion::Phase::menu`: negative is down, away from the chip).
pub const DROP: f32 = -4.;

/// The new session's menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchMenu {
    Project,
    /// The section the session goes in, or none (`section_pick.rs`).
    Section,
    Workspace,
    /// Where it runs: this computer, Cloud, or a server.
    Machine,
    /// The model panel: the agent and its model, who pays, the reasoning and the permissions.
    Model,
    /// Which of the agent's plan accounts new sessions start on (`account_chip.rs`).
    Account,
    /// The effort chip's levels.
    Effort,
    /// The permission mode chip's modes.
    Mode,
    /// The screen's background (`backdrop.rs`).
    Background,
}

/// A where-line menu beside its 28px chip, above everything: under it, or over it when `side` says so
/// (`menu_side.rs`).
pub fn menu_beside(side: Side, menu: impl IntoElement) -> impl IntoElement {
    let gap = px(menu_side::GAP);
    let (top, anchor, offset) = if side.above {
        (px(0.), Anchor::BottomLeft, -gap)
    } else {
        (px(28.), Anchor::TopLeft, gap)
    };
    div().absolute().left_0().top(top).child(
        deferred(
            anchored()
                .anchor(anchor)
                .offset(point(px(0.), offset))
                .snap_to_window_with_margin(px(menu_side::MARGIN))
                .child(menu),
        )
        .with_priority(1),
    )
}

/// How far a menu travels as it opens: away from its chip, so down under it and up over it.
pub fn drop_for(side: Side) -> f32 {
    if side.above { -DROP } else { DROP }
}

/// The model panel by its chip: under a new session's box, or over an open session's, docked at the window's foot.
pub fn menu_by_chip(menu: AnyElement, below: bool) -> AnyElement {
    if below {
        return menu_under_box(menu, true).into_any_element();
    }
    div()
        .absolute()
        .top_0()
        .left_0()
        .child(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .offset(point(px(0.), px(-8.)))
                    .snap_to_window_with_margin(px(12.))
                    .child(menu),
            )
            .with_priority(1),
        )
        .into_any_element()
}

/// A menu opened from a launch chip in the composer's strip, under the box (`composer_strip.rs`): 8px under the chip,
/// left- or right-aligned to it.
pub fn menu_under_box(menu: AnyElement, right: bool) -> impl IntoElement {
    let corner = div().absolute().top(px(28.));
    let corner = if right { corner.right_0() } else { corner.left_0() };
    corner.child(
        deferred(
            anchored()
                .anchor(if right { Anchor::TopRight } else { Anchor::TopLeft })
                // A classic box's toolbar sits 10px over its foot: its menus drop 8px under the box.
                .offset(point(
                    px(0.),
                    px(if nexus_desktop_services::paths::minimal_composer() {
                        8.
                    } else {
                        18.
                    }),
                ))
                .snap_to_window_with_margin(px(8.))
                .child(menu),
        )
        .with_priority(1),
    )
}

#[cfg(test)]
mod tests {
    use super::{PANEL_WIDTH, model_panel_width};

    #[test]
    fn the_model_panel_fits_a_narrow_window() {
        assert_eq!(model_panel_width(0.), PANEL_WIDTH, "before the first frame");
        assert_eq!(model_panel_width(1280.), PANEL_WIDTH);
        assert_eq!(model_panel_width(440.), 424., "the Ask Nexus panel");
    }
}
