//! The sidebar edge cue's rules: which waiting sessions the list's view does not show, which is nearest, where the
//! cue sits and how far the list scrolls to show a session. The app's `workspace/sidebar_edge_cue.rs` holds the cue's
//! view, which reads the list's marks after prepaint and draws the cue.

use gpui_kit::*;

use crate::rows::ROW;
use crate::session_drop::Place;

/// The cue's inset from the list's sides and from the edge it sits on.
pub const INSET: f32 = 8.;
/// The edge of the list the cue sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
}

/// Where a waiting session is in the window, top to bottom: its row's mark, or its folded project's head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub top: f32,
    pub bottom: f32,
    pub folded: bool,
}

impl Spot {
    pub fn of(bounds: Bounds<Pixels>, folded: bool) -> Self {
        Spot {
            top: bounds.top().into(),
            bottom: bounds.bottom().into(),
            folded,
        }
    }

    pub fn middle(self) -> f32 {
        (self.top + self.bottom) / 2.
    }
}

/// The waiting sessions out of sight: how many, the nearest one's index, and the edge it lies beyond.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Out {
    pub nearest: usize,
    pub edge: Edge,
    pub count: usize,
}

/// Which waiting sessions the list's view (`top` to `bottom`) does not show, and which is nearest. A row is in view
/// when its mark's middle is. A session in a folded project is out of view wherever its head is: it lies beyond the
/// edge its head lies beyond, and below when its head is in view. Nearest is the least distance from the view; the
/// first in list order wins a tie.
pub fn out_of_view(spots: &[Spot], top: f32, bottom: f32) -> Option<Out> {
    let mut count = 0;
    let mut nearest: Option<(f32, usize, Edge)> = None;
    for (ix, spot) in spots.iter().enumerate() {
        let middle = spot.middle();
        let (distance, edge) = if middle < top {
            (top - middle, Edge::Top)
        } else if middle > bottom {
            (middle - bottom, Edge::Bottom)
        } else if spot.folded {
            (0., Edge::Bottom)
        } else {
            continue;
        };
        count += 1;
        if nearest.is_none_or(|(best, _, _)| distance < best) {
            nearest = Some((distance, ix, edge));
        }
    }
    nearest.map(|(_, nearest, edge)| Out { nearest, edge, count })
}

/// The list's scroll offset (`offset`, 0 down to `-max`) that brings a session's row (`spot`) to the middle of the
/// view (`top` to `bottom`), or as near as the list scrolls.
pub fn offset_to_show(offset: f32, max: f32, spot: Spot, top: f32, bottom: f32) -> f32 {
    (offset + (top + bottom) / 2. - spot.middle()).clamp(-max.max(0.), 0.)
}

/// The cue's box in its view, whose origin is `frame`'s: a row inset from the list's sides, on the list's `edge`.
pub fn place(edge: Edge, list: Bounds<Pixels>, frame: Bounds<Pixels>) -> Bounds<Pixels> {
    let left = list.left() - frame.left() + px(INSET);
    let width = (list.size.width - px(INSET * 2.)).max(px(0.));
    let top = match edge {
        Edge::Top => list.top() - frame.top() + px(INSET),
        Edge::Bottom => list.bottom() - frame.top() - px(INSET + ROW),
    };
    Bounds::new(point(left, top), size(width, px(ROW)))
}

/// A waiting session the cue can point to.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub session: String,
    pub title: SharedString,
    pub project: SharedString,
    /// The folded project or section it is hidden in, to unfold.
    pub folded: Option<Place>,
    pub spot: Spot,
}

/// What the cue shows: the nearest waiting session out of sight, how many are, and where the cue goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub edge: Edge,
    pub count: usize,
    pub target: Target,
    pub place: Bounds<Pixels>,
}

/// What the list showed at its last prepaint, as far as the cue reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub marks: Vec<(SharedString, Bounds<Pixels>)>,
    pub list: Bounds<Pixels>,
    pub frame: Bounds<Pixels>,
    pub filtering: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn row(top: f32) -> Spot {
        Spot {
            top,
            bottom: top + 14.,
            folded: false,
        }
    }

    fn folded(top: f32) -> Spot {
        Spot {
            folded: true,
            ..row(top)
        }
    }

    #[test]
    fn no_cue_while_every_waiting_row_is_in_view() {
        assert_eq!(out_of_view(&[], 100., 500.), None);
        assert_eq!(out_of_view(&[row(120.), row(480.)], 100., 500.), None);
    }

    #[test]
    fn a_row_below_the_view_puts_the_cue_on_the_bottom_edge_and_one_above_on_the_top() {
        assert_eq!(
            out_of_view(&[row(120.), row(700.)], 100., 500.),
            Some(Out {
                nearest: 1,
                edge: Edge::Bottom,
                count: 1
            })
        );
        assert_eq!(
            out_of_view(&[row(20.), row(300.)], 100., 500.),
            Some(Out {
                nearest: 0,
                edge: Edge::Top,
                count: 1
            })
        );
    }

    #[test]
    fn the_nearest_of_several_out_of_sight_leads_and_all_are_counted() {
        let out = out_of_view(&[row(-400.), row(900.), row(540.), row(60.)], 100., 500.);
        assert_eq!(
            out,
            Some(Out {
                nearest: 3,
                edge: Edge::Top,
                count: 4
            })
        );
    }

    #[test]
    fn a_row_half_cut_by_the_edge_is_in_view_when_its_middle_is() {
        // Its mark runs from 490 to 504: the middle, 497, is in view.
        assert_eq!(out_of_view(&[row(490.)], 100., 500.), None);
        assert!(out_of_view(&[row(494.)], 100., 500.).is_some());
    }

    #[test]
    fn a_session_in_a_folded_project_is_out_of_sight_even_under_a_head_in_view() {
        assert_eq!(
            out_of_view(&[folded(200.)], 100., 500.),
            Some(Out {
                nearest: 0,
                edge: Edge::Bottom,
                count: 1
            })
        );
        // Its head in view is nearer than a row below the view.
        assert_eq!(
            out_of_view(&[row(600.), folded(200.)], 100., 500.).map(|out| (out.nearest, out.count)),
            Some((1, 2))
        );
        // A folded project above the view points up.
        assert_eq!(
            out_of_view(&[folded(10.)], 100., 500.).map(|out| out.edge),
            Some(Edge::Top)
        );
    }

    #[test]
    fn going_to_a_row_brings_it_to_the_middle_of_the_view_as_far_as_the_list_scrolls() {
        // The row's middle is at 707; the view's middle at 300.
        assert_eq!(offset_to_show(0., 1000., row(700.), 100., 500.), -407.);
        assert_eq!(
            offset_to_show(-200., 1000., row(20.), 100., 500.),
            0.,
            "not past the top"
        );
        assert_eq!(
            offset_to_show(0., 150., row(700.), 100., 500.),
            -150.,
            "not past the end"
        );
    }

    #[test]
    fn the_cue_sits_inside_the_list_on_its_edge() {
        let frame = Bounds::new(point(px(8.), px(40.)), size(px(260.), px(800.)));
        let list = Bounds::new(point(px(8.), px(240.)), size(px(260.), px(500.)));
        assert_eq!(
            place(Edge::Bottom, list, frame),
            Bounds::new(point(px(8.), px(700. - 8. - ROW)), size(px(244.), px(ROW)))
        );
        assert_eq!(
            place(Edge::Top, list, frame),
            Bounds::new(point(px(8.), px(208.)), size(px(244.), px(ROW)))
        );
    }
}
