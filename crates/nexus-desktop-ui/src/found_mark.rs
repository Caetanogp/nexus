//! The mark on a setting that Settings search (or a setup fix) opened on: a line in the text ink runs once around the
//! setting's edge, clockwise from its top-left corner, holds closed, then fades (design `pag_eQbwFcurhIgw`, "Trace,
//! quick"). `settings_fields.rs` draws it behind each field; this module holds its timing and its geometry.

use std::time::Duration;

use gpui_kit::{Bounds, Hsla, PathBuilder, Pixels, Window, point, px};

/// How long each step of the mark takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// The line running around the edge.
    pub draw: Duration,
    /// The closed line, held still.
    pub hold: Duration,
    /// The line fading away.
    pub fade: Duration,
}

/// The default: the line runs round in `motion::PANEL`, holds 600 ms and fades over `motion::SLOW`.
pub const QUICK: Timing = Timing {
    draw: crate::motion::PANEL,
    hold: Duration::from_millis(600),
    fade: crate::motion::SLOW,
};

impl Timing {
    /// The whole mark, from the pick to the last frame.
    pub fn total(self) -> Duration {
        self.draw + self.hold + self.fade
    }

    /// How much of the line shows and how strongly, `into` the mark: (0 to 1 of the way round, 0 to 1 opacity).
    /// Both steps move on the standard curve. Under less motion the closed line shows through the draw and the
    /// hold, and then goes in one step.
    pub fn at(self, into: Duration, reduce_motion: bool) -> (f32, f32) {
        let shown = self.draw + self.hold;
        if reduce_motion {
            return if into < shown { (1., 1.) } else { (1., 0.) };
        }
        if into < self.draw {
            let t = into.as_secs_f32() / self.draw.as_secs_f32().max(f32::EPSILON);
            return (crate::motion::standard(t), 1.);
        }
        if into < shown {
            return (1., 1.);
        }
        let t = (into - shown).as_secs_f32() / self.fade.as_secs_f32().max(f32::EPSILON);
        (1., 1. - crate::motion::standard(t.min(1.)))
    }
}

/// The line's width (px).
pub const STROKE: f32 = 1.5;

/// The corner radii of a field's edge, clockwise from the top-left, in px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}

impl Radii {
    pub fn all(radius: f32) -> Self {
        Self {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        }
    }
}

/// Segments in a quarter circle: enough for a 12 px corner to read round.
const ARC_STEPS: usize = 8;

/// The closed outline of a `width` by `height` box with `radii`, moved `offset` px out of the box (negative: into
/// it), as points in px from the box's top-left. It starts at the end of the top-left corner and runs clockwise back
/// to there, so the last point is the first.
pub fn outline(width: f32, height: f32, radii: Radii, offset: f32) -> Vec<(f32, f32)> {
    let (x0, y0, x1, y1) = (-offset, -offset, width + offset, height + offset);
    let limit = ((x1 - x0) / 2.).min((y1 - y0) / 2.).max(0.);
    // A square corner stays square; a round one keeps its centre, so the line runs parallel to the edge.
    let r = |radius: f32| {
        if radius <= 0. {
            0.
        } else {
            (radius + offset).clamp(0., limit)
        }
    };
    let (tl, tr, br, bl) = (
        r(radii.top_left),
        r(radii.top_right),
        r(radii.bottom_right),
        r(radii.bottom_left),
    );
    let mut points = vec![(x0 + tl, y0)];
    let mut corner = |cx: f32, cy: f32, radius: f32, from: f32| {
        if radius <= 0. {
            points.push((cx, cy));
            return;
        }
        for step in 1..=ARC_STEPS {
            let angle = (from + 90. * step as f32 / ARC_STEPS as f32).to_radians();
            points.push((cx + radius * angle.cos(), cy + radius * angle.sin()));
        }
    };
    // Each straight edge ends where the next corner's arc starts; a square corner is its own point.
    corner(x1 - tr, y0 + tr, tr, -90.);
    corner(x1 - br, y1 - br, br, 0.);
    corner(x0 + bl, y1 - bl, bl, 90.);
    corner(x0 + tl, y0 + tl, tl, 180.);
    points.push((x0 + tl, y0));
    points.dedup();
    points
}

/// The first `fraction` (0 to 1) of the path through `points`, by length.
pub fn trimmed(points: &[(f32, f32)], fraction: f32) -> Vec<(f32, f32)> {
    let fraction = fraction.clamp(0., 1.);
    let length = |a: (f32, f32), b: (f32, f32)| ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let total: f32 = points.windows(2).map(|w| length(w[0], w[1])).sum();
    let mut left = total * fraction;
    let mut out = Vec::new();
    let Some(&first) = points.first() else {
        return out;
    };
    out.push(first);
    for w in points.windows(2) {
        let step = length(w[0], w[1]);
        if left >= step {
            out.push(w[1]);
            left -= step;
            continue;
        }
        if left > 0. && step > 0. {
            let t = left / step;
            out.push((w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t));
        }
        break;
    }
    out
}

/// Paint the first `fraction` of the line round `bounds`, in `color`.
pub fn paint(bounds: Bounds<Pixels>, radii: Radii, offset: f32, fraction: f32, color: Hsla, window: &mut Window) {
    if fraction <= 0. || color.a <= 0. {
        return;
    }
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let points = trimmed(&outline(width, height, radii, offset), fraction);
    if points.len() < 2 {
        return;
    }
    let mut path = PathBuilder::stroke(px(STROKE));
    for (ix, (x, y)) in points.into_iter().enumerate() {
        let at = point(bounds.origin.x + px(x), bounds.origin.y + px(y));
        if ix == 0 {
            path.move_to(at);
        } else {
            path.line_to(at);
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn length(points: &[(f32, f32)]) -> f32 {
        points
            .windows(2)
            .map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt())
            .sum()
    }

    #[test]
    fn a_square_box_runs_its_perimeter_clockwise_from_the_top_left() {
        let points = outline(100., 40., Radii::all(0.), 0.);
        assert_eq!(points, vec![(0., 0.), (100., 0.), (100., 40.), (0., 40.), (0., 0.)]);
        assert!((length(&points) - 280.).abs() < 1e-3);
    }

    #[test]
    fn round_corners_shorten_the_line_by_the_arcs() {
        let r = 6.;
        let expected = 2. * (100. + 40.) - 8. * r + std::f32::consts::TAU * r;
        let points = outline(100., 40., Radii::all(r), 0.);
        assert!((length(&points) - expected).abs() < 0.2, "{}", length(&points));
        assert_eq!(points.first(), points.last());
        assert_eq!(points[0], (r, 0.));
    }

    #[test]
    fn an_offset_moves_the_line_out_of_the_box() {
        let points = outline(100., 40., Radii::all(0.), 1.);
        assert_eq!(points[1], (101., -1.));
        let inside = outline(100., 40., Radii::all(6.), -1.);
        assert_eq!(inside[0], (6., 1.));
    }

    #[test]
    fn radii_never_pass_half_the_box() {
        let points = outline(20., 10., Radii::all(40.), 0.);
        assert!(
            points
                .iter()
                .all(|&(x, y)| (-1e-3..=20.001).contains(&x) && (-1e-3..=10.001).contains(&y))
        );
    }

    #[test]
    fn a_trim_keeps_that_share_of_the_length() {
        let points = outline(100., 40., Radii::all(6.), 0.);
        let total = length(&points);
        for fraction in [0., 0.25, 0.5, 0.9, 1.] {
            assert!((length(&trimmed(&points, fraction)) - total * fraction).abs() < 0.01);
        }
        assert_eq!(trimmed(&points, 0.5)[0], points[0]);
    }

    #[test]
    fn the_mark_draws_holds_then_fades() {
        let ms = Duration::from_millis;
        assert_eq!(QUICK.total(), ms(280 + 600 + 600));
        assert_eq!(QUICK.at(ms(0), false), (0., 1.));
        let (half, _) = QUICK.at(ms(140), false);
        assert!(half > 0.2 && half < 0.8);
        assert_eq!(QUICK.at(ms(280), false), (1., 1.));
        assert_eq!(QUICK.at(ms(800), false), (1., 1.));
        let (_, fading) = QUICK.at(ms(1180), false);
        assert!(fading > 0. && fading < 1.);
        assert_eq!(QUICK.at(ms(1480), false), (1., 0.));
    }

    #[test]
    fn less_motion_shows_the_closed_line_then_drops_it() {
        let ms = Duration::from_millis;
        assert_eq!(QUICK.at(ms(0), true), (1., 1.));
        assert_eq!(QUICK.at(ms(879), true), (1., 1.));
        assert_eq!(QUICK.at(ms(880), true), (1., 0.));
    }
}
