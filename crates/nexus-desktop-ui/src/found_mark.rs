//! The mark on a setting that Settings search (or a setup fix) opened on (design `pag_eQbwFcurhIgw`). By default a
//! line in the text ink runs once around the setting's edge, clockwise from its top-left corner, holds closed, then
//! fades ("Trace, quick"). The person can pick another [`Style`] and its [`Timing`] in Settings › Appearance › "Mark a
//! found setting"; the app keeps the choice in [`FoundMark`], a global. `settings_fields.rs` draws the mark on each
//! field; this module holds its styles, its timing and its geometry.

use std::time::Duration;

use gpui_kit::{App, Bounds, Global, Hsla, PathBuilder, Pixels, Window, point, px};

/// How a found setting shows where it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    /// A line runs once around it, then fades.
    #[default]
    Trace,
    /// Its edge lights up, then fades.
    Edge,
    /// It fills as if pointed at, then fades.
    Fill,
    /// The rest of the page fades for a moment.
    StepBack,
    /// Its content rises into place over a fill.
    Rise,
    /// No mark. The page still moves to it.
    Off,
}

impl Style {
    pub const ALL: [Style; 6] = [
        Style::Trace,
        Style::Edge,
        Style::Fill,
        Style::StepBack,
        Style::Rise,
        Style::Off,
    ];

    /// Its name in `settings.json`.
    pub fn key(self) -> &'static str {
        match self {
            Style::Trace => "trace",
            Style::Edge => "edge",
            Style::Fill => "fill",
            Style::StepBack => "step-back",
            Style::Rise => "rise",
            Style::Off => "off",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.key() == key)
    }

    /// Its name in Settings (English: the key `tr` translates).
    pub fn label(self) -> &'static str {
        match self {
            Style::Trace => "Trace",
            Style::Edge => "Edge",
            Style::Fill => "Fill",
            Style::StepBack => "Step back",
            Style::Rise => "Name rises",
            Style::Off => "Off",
        }
    }

    /// Its one line in Settings (English).
    pub fn detail(self) -> &'static str {
        match self {
            Style::Trace => "A line runs once around it, then fades.",
            Style::Edge => "Its edge lights up, then fades.",
            Style::Fill => "It fills as if pointed at, then fades.",
            Style::StepBack => "The rest of the page fades for a moment.",
            Style::Rise => "Its name rises into place over a fill.",
            Style::Off => "No mark. The page still moves to it.",
        }
    }
}

/// The person's choice: a style and its timing. The default is the quick trace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoundMark {
    pub style: Style,
    pub timing: Timing,
}

impl Default for FoundMark {
    fn default() -> Self {
        Self {
            style: Style::Trace,
            timing: QUICK,
        }
    }
}

impl Global for FoundMark {}

/// The mark the person chose, or the default before the app read it.
pub fn current(cx: &App) -> FoundMark {
    cx.try_global::<FoundMark>().copied().unwrap_or_default()
}

/// Use `mark` from the next arrival on.
pub fn set(mark: FoundMark, cx: &mut App) {
    cx.set_global(mark);
}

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

/// The trace's other named speed: the line runs round in `motion::SLOW`.
pub const CALM: Timing = Timing {
    draw: crate::motion::SLOW,
    ..QUICK
};

/// What each step may be, and its step, in ms (Settings › "Mark a found setting" › Fine-tune).
pub const DRAW_MS: (u32, u32, u32) = (100, 1000, 20);
pub const HOLD_MS: (u32, u32, u32) = (0, 2000, 100);
pub const FADE_MS: (u32, u32, u32) = (100, 1500, 100);

impl Timing {
    /// A timing from ms, each step held to its range and its step.
    pub fn from_ms(draw: u32, hold: u32, fade: u32) -> Self {
        let fit = |value: u32, (min, max, step): (u32, u32, u32)| {
            let value = value.clamp(min, max);
            Duration::from_millis(u64::from(min + (value - min + step / 2) / step * step).min(u64::from(max)))
        };
        Self {
            draw: fit(draw, DRAW_MS),
            hold: fit(hold, HOLD_MS),
            fade: fit(fade, FADE_MS),
        }
    }

    /// Each step in ms: draw, hold, fade.
    pub fn ms(self) -> (u32, u32, u32) {
        let ms = |d: Duration| u32::try_from(d.as_millis()).unwrap_or(u32::MAX);
        (ms(self.draw), ms(self.hold), ms(self.fade))
    }

    /// The speed's name, when it is one: Quick or Calm (English).
    pub fn name(self) -> Option<&'static str> {
        match self {
            t if t == QUICK => Some("Quick"),
            t if t == CALM => Some("Calm"),
            _ => None,
        }
    }

    /// The whole mark, from the pick to the last frame.
    pub fn total(self) -> Duration {
        self.draw + self.hold + self.fade
    }

    /// How far the mark has come in and how strongly it shows, `into` the mark: (0 to 1 of its way in, 0 to 1 of its
    /// strength). For the trace the first is how much of the line is drawn. Both steps move on the standard curve.
    /// Under less motion the whole mark shows through the draw and the hold, and then goes in one step.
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

/// Paint the first `fraction` of a `width` px line round `bounds`, in `color`.
pub fn paint(
    bounds: Bounds<Pixels>,
    radii: Radii,
    offset: f32,
    fraction: f32,
    width: f32,
    color: Hsla,
    window: &mut Window,
) {
    if fraction <= 0. || color.a <= 0. {
        return;
    }
    let points = trimmed(
        &outline(
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
            radii,
            offset,
        ),
        fraction,
    );
    if points.len() < 2 {
        return;
    }
    let mut path = PathBuilder::stroke(px(width));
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
    fn every_style_reads_back_from_its_key() {
        for style in Style::ALL {
            assert_eq!(Style::parse(style.key()), Some(style));
        }
        assert_eq!(Style::parse("glow"), None);
        assert_eq!(FoundMark::default().style, Style::Trace);
        assert_eq!(FoundMark::default().timing, QUICK);
    }

    #[test]
    fn a_timing_from_ms_keeps_to_each_range_and_step() {
        assert_eq!(Timing::from_ms(280, 600, 600), QUICK);
        assert_eq!(Timing::from_ms(600, 600, 600), CALM);
        assert_eq!(Timing::from_ms(0, 9_000, 50).ms(), (100, 2000, 100));
        assert_eq!(Timing::from_ms(291, 649, 1449).ms(), (300, 600, 1400));
        assert_eq!(Timing::from_ms(99_999, 0, 99_999).ms(), (1000, 0, 1500));
    }

    #[test]
    fn the_speed_is_named_only_at_its_points() {
        assert_eq!(QUICK.name(), Some("Quick"));
        assert_eq!(CALM.name(), Some("Calm"));
        assert_eq!(Timing::from_ms(300, 600, 600).name(), None);
    }

    #[test]
    fn less_motion_shows_the_closed_line_then_drops_it() {
        let ms = Duration::from_millis;
        assert_eq!(QUICK.at(ms(0), true), (1., 1.));
        assert_eq!(QUICK.at(ms(879), true), (1., 1.));
        assert_eq!(QUICK.at(ms(880), true), (1., 0.));
    }
}
