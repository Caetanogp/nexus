//! Facets: how a bot looks. Each bot mark is built the way the Nexus mark is built (F5, the 11-layer cut). Every layer
//! is the last one turned and shrunk to sit inside it. The line is thin at the rim, heaviest a third of the way in,
//! and thin again at the core. Only the outline changes per bot. One ink, no colour, no faces. Nexus itself is the real
//! mark ([`crate::motion::avatar`]), never redrawn. The canvas's `facets.py` is the source of every number here.

use std::f32::consts::{PI, TAU};

use gpui_kit::{
    Bounds, Hsla, IntoElement, ParentElement as _, PathBuilder, Pixels, Styled as _, canvas, div, point, px,
};

/// The logo's numbers: layers, line width as a share of the gap, the weight at the rim, its peak and the core.
const N: usize = 11;
const WFAC: f32 = 0.7;
const EDGE: f32 = 0.12;
const PEAK: f32 = 0.3;
const CORE: f32 = 0.12;
/// The rim's radius and the half side of the view, in the logo's units.
const R0: f32 = 96.;
const VIEW: f32 = 94.;
/// How far a polygon's sides bow toward the circle at the rim, and how fast that fades inward.
const BULGE: f32 = 0.32;
const DECAY: f32 = 0.7;
/// Points per side of a polygon.
const STEPS: usize = 8;
/// A point-up triangle sits low, so it moves up this much (logo units).
const TRIANGLE_NUDGE: f32 = 22.;
/// While a bot works its mark turns once in this long, as the Nexus mark does (`motion::mark::TURN`).
const WORKING_TURN: std::time::Duration = std::time::Duration::from_millis(14_000);
/// Under less motion a working bot's mark stands this far turned instead.
const WORKING_TURN_DEG: f32 = 12.;

/// The layer shrink of the hexagon logo (112° over 16 layers), so every mark opens the same in the middle.
fn ratio() -> f32 {
    (PI / 6.).cos() / (PI / 6. - (112f32 / 16.).to_radians()).cos()
}

/// The outline a bot's mark is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Look {
    Triangle,
    Diamond,
    Pentagon,
    Orbit,
    Page,
    Lens,
}

impl Look {
    /// What a new bot can pick, in the canvas's order.
    pub const ALL: [Look; 6] = [
        Look::Triangle,
        Look::Diamond,
        Look::Pentagon,
        Look::Orbit,
        Look::Page,
        Look::Lens,
    ];

    /// The name the Gateway stores in a bot's `avatar`.
    pub fn key(self) -> &'static str {
        match self {
            Look::Triangle => "triangle",
            Look::Diamond => "diamond",
            Look::Pentagon => "pentagon",
            Look::Orbit => "orbit",
            Look::Page => "page",
            Look::Lens => "lens",
        }
    }

    /// The name a person reads.
    pub fn label(self) -> &'static str {
        match self {
            Look::Triangle => "Triangle",
            Look::Diamond => "Diamond",
            Look::Pentagon => "Pentagon",
            Look::Orbit => "Orbit",
            Look::Page => "Page",
            Look::Lens => "Lens",
        }
    }

    /// A stored `avatar`. The canvas's own keys (`ice`, `apricot`…) read too.
    pub fn parse(avatar: &str) -> Option<Look> {
        Some(match avatar.trim().to_ascii_lowercase().as_str() {
            "triangle" | "ice" => Look::Triangle,
            "diamond" | "apricot" => Look::Diamond,
            "pentagon" | "mint" => Look::Pentagon,
            "orbit" | "iris" => Look::Orbit,
            "page" | "orchid" => Look::Page,
            "lens" => Look::Lens,
            _ => return None,
        })
    }

    /// A bot's look: the one it saved, else one picked from its id, so it looks the same everywhere and every time.
    pub fn of(avatar: Option<&str>, id: &str) -> Look {
        avatar.and_then(Look::parse).unwrap_or_else(|| {
            let hash = id
                .bytes()
                .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
            Look::ALL[hash as usize % Look::ALL.len()]
        })
    }

    fn sides(self) -> Option<usize> {
        match self {
            Look::Triangle => Some(3),
            Look::Diamond => Some(4),
            Look::Pentagon => Some(5),
            _ => None,
        }
    }
}

/// Layers and the thinnest line (pixels) at `size`. At 11 layers a 16 px mark is a blur of hairlines, so small marks
/// keep the recipe with fewer whole-pixel lines.
pub fn cut(size: f32) -> (usize, f32) {
    if size <= 20. {
        (3, 1.)
    } else if size <= 32. {
        (4, 1.)
    } else if size <= 56. {
        (6, 0.9)
    } else {
        (N, 0.)
    }
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

/// Layer `i`'s weight (1 is the heaviest) out of `n`.
fn weight(i: usize, n: usize) -> f32 {
    let u = (i as f32 - 1.) / (n.max(2) - 1) as f32;
    if u < PEAK {
        EDGE + (1. - EDGE) * smooth(u / PEAK)
    } else {
        1. - (1. - CORE) * smooth((u - PEAK) / (1. - PEAK))
    }
}

/// `(radius, angle)` of layers 0 to `n`. Polygons turn just enough for each layer to touch the last one's sides.
/// Fewer layers take bigger steps, so the opening stays the same.
fn layers(look: Look, n: usize) -> Vec<(f32, f32)> {
    let ratio = ratio().powf(N as f32 / n as f32);
    let (turn, a0) = match look.sides() {
        Some(k) => {
            let half = PI / k as f32;
            (half - (half.cos() / ratio).min(1.).acos(), -PI / 2.)
        }
        None => {
            // A smooth outline has no corners to nest against: half the turn, the heaviest layer upright.
            let turn = (112f32 / 16. / 2.).to_radians() * N as f32 / n as f32;
            // Python's `round`, as the canvas draws it: 2.5 rounds to 2.
            (turn, -turn * (1. + PEAK * (n as f32 - 1.)).round_ties_even())
        }
    };
    (0..=n)
        .map(|i| (R0 * ratio.powi(i as i32), a0 + turn * i as f32))
        .collect()
}

fn polygon(k: usize, r: f32, a: f32, bulge: f32) -> Vec<[f32; 2]> {
    let corner = |i: usize| {
        let t = a + TAU * i as f32 / k as f32;
        [r * t.cos(), r * t.sin()]
    };
    let mut out = Vec::with_capacity(k * STEPS);
    for i in 0..k {
        let (from, to) = (corner(i), corner((i + 1) % k));
        for s in 0..STEPS {
            let u = s as f32 / STEPS as f32;
            let t = a + TAU * (i as f32 + u) / k as f32;
            let c = [from[0] + (to[0] - from[0]) * u, from[1] + (to[1] - from[1]) * u];
            let o = [r * t.cos(), r * t.sin()];
            out.push([c[0] + (o[0] - c[0]) * bulge, c[1] + (o[1] - c[1]) * bulge]);
        }
    }
    out
}

fn smooth_outline(look: Look, r: f32, a: f32) -> Vec<[f32; 2]> {
    let points: Vec<[f32; 2]> = match look {
        Look::Orbit => (0..48)
            .map(|i| {
                let t = TAU * i as f32 / 48.;
                [r * t.cos(), r * 0.64 * t.sin()]
            })
            .collect(),
        Look::Lens => {
            let half: Vec<[f32; 2]> = (0..24)
                .map(|k| {
                    let t = PI * k as f32 / 23.;
                    [r * t.cos(), r * 0.42 * t.sin()]
                })
                .collect();
            half.iter()
                .copied()
                .chain(half.iter().map(|&[x, y]| [-x, -y]))
                .collect()
        }
        _ => {
            // A page: a tall rounded rectangle.
            let (w, h, rr) = (r * 0.7, r, r * 0.24);
            [(w, -h, -90f32), (w, h, 0.), (-w, h, 90.), (-w, -h, 180.)]
                .into_iter()
                .flat_map(|(cx, cy, a0)| {
                    (0..5).map(move |k| {
                        let t = (a0 + 22.5 * k as f32).to_radians();
                        [cx - rr.copysign(cx) + rr * t.cos(), cy - rr.copysign(cy) + rr * t.sin()]
                    })
                })
                .collect()
        }
    };
    let (sin, cos) = a.sin_cos();
    points
        .into_iter()
        .map(|[x, y]| [x * cos - y * sin, x * sin + y * cos])
        .collect()
}

/// One stroked outline, in logo units (the view is ±94 across).
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub points: Vec<[f32; 2]>,
    pub width: f32,
}

/// The outlines of `look` drawn at `size` pixels, rim first.
pub fn strokes(look: Look, size: f32) -> Vec<Stroke> {
    let (n, min_px) = cut(size);
    let at = layers(look, n);
    let unit = 2. * VIEW / size;
    (1..=n)
        .map(|i| {
            let (r, a) = at[i];
            let inner = i.min(n - 1);
            let gap = at[inner].0 - at[inner + 1].0;
            let thin = if n < N { 0.45 } else { 1. };
            let width = (gap * WFAC * weight(i, n) * thin).max(min_px * unit);
            let points = match look.sides() {
                Some(k) => polygon(k, r, a, (BULGE * DECAY.powf(i as f32 * N as f32 / n as f32)).min(1.)),
                None => smooth_outline(look, r, a),
            };
            Stroke { points, width }
        })
        .collect()
}

impl Look {
    /// A new bot's look: the first shape no bot in `taken` has yet, else the one fewest bots have.
    pub fn next_unused(taken: &[Look]) -> Look {
        Look::ALL
            .into_iter()
            .min_by_key(|look| taken.iter().filter(|t| *t == look).count())
            .unwrap_or(Look::Triangle)
    }
}

/// Paints `lines` turned by `turn` radians into `bounds`.
fn paint(lines: &[Stroke], nudge: f32, turn: f32, color: Hsla, bounds: Bounds<Pixels>, window: &mut gpui_kit::Window) {
    let scale = f32::from(bounds.size.width) / (2. * VIEW);
    let center = bounds.center();
    let (sin, cos) = turn.sin_cos();
    for line in lines {
        let placed: Vec<_> = line
            .points
            .iter()
            .map(|&[x, y]| {
                // Turned in place, then moved (SVG's `translate(..) rotate(..)`).
                let (x, y) = (x * cos - y * sin, x * sin + y * cos + nudge);
                point(center.x + px(x * scale), center.y + px(y * scale))
            })
            .collect();
        let mut path = PathBuilder::stroke(px(line.width * scale));
        path.add_polygon(&placed, true);
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

/// A bot's mark, `size` pixels in one ink. While the bot works its lines turn, once in [`crate::motion::mark::TURN`]
/// as the Nexus mark does; under less motion a working mark stands a little turned instead. `id` keeps the turn.
/// Nexus itself is never a facet: draw [`crate::motion::avatar`].
pub fn facet(
    id: impl Into<gpui_kit::ElementId>,
    look: Look,
    size: f32,
    color: Hsla,
    working: bool,
) -> gpui_kit::AnyElement {
    use gpui_kit::{Animation, AnimationExt as _};
    let lines = std::rc::Rc::new(strokes(look, size));
    let nudge = if look == Look::Triangle { TRIANGLE_NUDGE } else { 0. };
    let frame = div().size(px(size)).flex_none();
    if !working {
        return frame
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| paint(&lines, nudge, 0., color, bounds, window),
                )
                .size_full(),
            )
            .into_any_element();
    }
    frame
        .with_animation(
            id,
            Animation::new(WORKING_TURN).repeat().with_max_fps(30.),
            move |frame, phase| {
                let lines = lines.clone();
                frame.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, cx| {
                            let turn = if cx.reduce_motion() {
                                WORKING_TURN_DEG.to_radians()
                            } else {
                                phase * TAU
                            };
                            paint(&lines, nudge, turn, color, bounds, window)
                        },
                    )
                    .size_full(),
                )
            },
        )
        .into_any_element()
}

#[cfg(test)]
#[path = "facet_tests.rs"]
mod tests;
