//! A full-width row's rounded corners where it meets its card's (`card_frame` in the app's pages).

use gpui_kit::*;

/// The radius of a row's corner where it meets its `card_frame`'s rounded corner: the card's radius less its 1 px ring.
pub const CARD_ROW_RADIUS: f32 = crate::tokens::GROUP_RADIUS - 1.;

/// Which rounded edges of its card a full-width row meets. GPUI clips a card's rows to a rectangle, not to the card's
/// rounded corners. So a row that fills (on hover, when selected or open, or when Settings opens on it) rounds the
/// corners it shares with the card itself, with `card_edge`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CardEdge {
    pub top: bool,
    pub bottom: bool,
}

impl CardEdge {
    /// A row with a row above it and a row below it.
    pub const MIDDLE: Self = Self {
        top: false,
        bottom: false,
    };
    /// The card's first row, with a row below it.
    pub const TOP: Self = Self {
        top: true,
        bottom: false,
    };
    /// The card's last row, with a row above it.
    pub const BOTTOM: Self = Self {
        top: false,
        bottom: true,
    };
    /// The card's only row.
    pub const ONLY: Self = Self {
        top: true,
        bottom: true,
    };

    /// The row at `ix` of a card's `count` rows.
    pub fn of(ix: usize, count: usize) -> Self {
        Self {
            top: ix == 0,
            bottom: ix + 1 == count,
        }
    }

    /// The row at `ix` of rows that show only where `shown` is true, as `group` leaves out a `None` row. A row that
    /// does not show meets no edge.
    pub fn among(shown: &[bool], ix: usize) -> Self {
        if !shown.get(ix).copied().unwrap_or(false) {
            return Self::MIDDLE;
        }
        Self {
            top: !shown[..ix].contains(&true),
            bottom: !shown[ix + 1..].contains(&true),
        }
    }

    /// This edge, less its bottom while `more` shows under the row in the same card.
    pub fn above(self, more: bool) -> Self {
        Self {
            bottom: self.bottom && !more,
            ..self
        }
    }

    /// The row's corners: `radius` where it meets the card, square elsewhere.
    pub fn corners(self, radius: f32) -> Corners<Pixels> {
        let at = |meets: bool| if meets { px(radius) } else { px(0.) };
        Corners {
            top_left: at(self.top),
            top_right: at(self.top),
            bottom_right: at(self.bottom),
            bottom_left: at(self.bottom),
        }
    }
}

/// Rounds the corners a full-width row shares with its `card_frame` (`CardEdge`), so its fill follows the card's
/// curve.
pub fn card_edge<E: Styled>(row: E, edge: CardEdge) -> E {
    edge_corners(row, edge, CARD_ROW_RADIUS)
}

/// `card_edge` for a card of another shape: `radius` is the card's radius less its ring.
pub fn edge_corners<E: Styled>(row: E, edge: CardEdge, radius: f32) -> E {
    let corners = edge.corners(radius);
    row.rounded_tl(corners.top_left)
        .rounded_tr(corners.top_right)
        .rounded_br(corners.bottom_right)
        .rounded_bl(corners.bottom_left)
}
