//! The crew ring: the canon's running arc cut into one arc per live sub-agent, the mark at the head of the line under a
//! transcript while its lead waits on its crew (design "Session: live sub-agent line", board L0). Each arc wears its
//! agent's state: running in the text ink, queued in `text-3` at 40 %, needs you in the waiting yellow. The ring turns
//! as one, once in 2.4 s. When an agent ends its arc shrinks to nothing and fades, and the others slide round to close
//! the gap; a new one grows in from nothing. Under less motion it holds still and every change lands at once, but the
//! arcs still count the agents and show each one's state.
//!
//! A proposal: the canon has no mark that counts agents.

use std::time::{Duration, Instant};

use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Element, ElementId, GlobalElementId, Hsla, InspectorElementId,
    IntoElement, LayoutId, PathBuilder, Pixels, Rgba, SharedString, Styled as _, Window, canvas, point, px,
};

use super::tween::{Course, Tween};
use super::{LOOP_FPS, UI, UI_LONG, ease_out};
use crate::palette::Mark;
use crate::palette::Palette;

/// The ring's box, its radius and its stroke (px).
pub const SIZE: f32 = 16.;
const RADIUS: f32 = 6.;
const STROKE: f32 = 1.75;
/// The space between two arcs, past their round caps (px along the ring).
const GAP: f32 = 2.6;
/// A lone agent's arc: the canon's running mark, a little longer.
const LONE: f32 = 0.72;
/// Arcs past this many are not drawn: six still read as six at 16 px.
pub const MAX_ARCS: usize = 6;
/// One turn (`--nx-motion-shimmer`), linear.
pub const TURN: Duration = Duration::from_millis(2400);
/// Where the first arc starts: twelve o'clock.
const TOP: f32 = -90.;

/// One live agent's arc: `key` (its call id) keeps the arc across frames, so an arc that leaves shrinks in place.
#[derive(Clone, Debug, PartialEq)]
pub struct RingArc {
    pub key: SharedString,
    pub mark: Mark,
}

/// Where arc `k` of `n` starts and how long it is, in degrees clockwise from three o'clock. A lone arc is 72 % of the
/// ring; more share it, each 360°/n less the gap and its two half caps. Past [`MAX_ARCS`] the ring draws six.
pub fn layout(n: usize) -> Vec<(f32, f32)> {
    let n = n.min(MAX_ARCS);
    let circumference = std::f32::consts::TAU * RADIUS;
    let degrees = |length: f32| length / circumference * 360.;
    match n {
        0 => vec![],
        1 => vec![(TOP, 360. * LONE)],
        n => {
            let slot = circumference / n as f32;
            let length = degrees((slot - GAP - STROKE).max(0.01));
            (0..n).map(|k| (TOP + k as f32 * 360. / n as f32, length)).collect()
        }
    }
}

/// An arc's colour by its agent's state; None for one that ended, which has no arc.
pub fn arc_color(mark: Mark, palette: Palette) -> Option<Hsla> {
    match mark {
        Mark::Running => Some(palette.foreground),
        Mark::Idle => Some(palette.text_3().opacity(0.4)),
        Mark::Needs => Some(palette.status_waiting),
        Mark::Done | Mark::Failed | Mark::Stopped => None,
    }
}

/// The arcs the ring draws: the live ones, in order, at most [`MAX_ARCS`].
pub fn live(arcs: &[RingArc]) -> Vec<&RingArc> {
    arcs.iter()
        .filter(|arc| !matches!(arc.mark, Mark::Done | Mark::Failed | Mark::Stopped))
        .take(MAX_ARCS)
        .collect()
}

/// The ring for `arcs` (in the rows' order), turning unless motion is reduced. `id` must be stable per session.
pub fn crew_ring(id: impl Into<SharedString>, arcs: &[RingArc], palette: Palette) -> impl IntoElement {
    let id: SharedString = id.into();
    let targets = relayout(
        live(arcs)
            .into_iter()
            .map(|arc| Target {
                key: arc.key.clone(),
                start: TOP,
                length: 0.,
                color: arc_color(arc.mark, palette).unwrap_or(palette.foreground),
            })
            .collect(),
    );
    CrewRing {
        id: ElementId::Name(format!("{id}-arcs").into()),
        targets,
        turn: 0.,
    }
    .with_animation(
        ElementId::Name(format!("{id}-turn").into()),
        Animation::new(TURN).repeat().with_max_fps(LOOP_FPS),
        |ring, delta| ring.turned(delta),
    )
}

/// Place each target at its slot of [`layout`] for their count.
fn relayout(mut targets: Vec<Target>) -> Vec<Target> {
    let slots = layout(targets.len());
    for (target, (start, length)) in targets.iter_mut().zip(slots) {
        target.start = start;
        target.length = length;
    }
    targets
}

#[derive(Clone, Debug)]
struct Target {
    key: SharedString,
    start: f32,
    length: f32,
    color: Hsla,
}

/// An arc on screen: where it is going and where it came from.
#[derive(Clone, Debug)]
struct Slot {
    key: SharedString,
    start: Course,
    length: Course,
    /// 1 while it lives, to 0 as it leaves.
    fade: Course,
    /// The colour it fades from and to, and how far (0 to 1).
    from: Hsla,
    to: Hsla,
    mix: Course,
    leaving: bool,
}

const MOVE: Tween = Tween::new(UI_LONG, ease_out);
const FADE: Tween = Tween::new(UI, ease_out);

/// The ring's arcs between frames, by key.
#[derive(Clone, Debug, Default)]
struct RingState {
    slots: Vec<Slot>,
}

/// One frame's arc: start and length in degrees, and its colour with its fade applied.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    start: f32,
    length: f32,
    color: Hsla,
}

impl RingState {
    /// Head for `targets` at `now`. The first frame lands in place; `instant` (less motion) lands every frame in place
    /// and drops what leaves.
    fn update(&mut self, targets: &[Target], first: bool, instant: bool, now: Instant) {
        let settle = first || instant;
        for slot in &mut self.slots {
            if !targets.iter().any(|t| t.key == slot.key) && !slot.leaving {
                // Shrinks where it is, and fades.
                slot.leaving = true;
                slot.length.retarget(0., now, &MOVE);
                slot.fade.retarget(0., now, &FADE);
            }
        }
        for target in targets {
            match self.slots.iter_mut().find(|slot| slot.key == target.key) {
                Some(slot) => {
                    if slot.leaving {
                        // Back before it left: grow again from where it is.
                        slot.leaving = false;
                        slot.fade.retarget(1., now, &FADE);
                    }
                    slot.start.retarget(target.start, now, &MOVE);
                    slot.length.retarget(target.length, now, &MOVE);
                    if slot.to != target.color {
                        let (mix, _) = slot.mix.at(now, &FADE);
                        slot.from = lerp(slot.from, slot.to, mix);
                        slot.to = target.color;
                        slot.mix = Course::new(0., now);
                        slot.mix.retarget(1., now, &FADE);
                    }
                }
                None => {
                    // A new arc grows in from nothing at its place; one drawn with the ring sits in place.
                    let mut length = Course::new(if settle { target.length } else { 0. }, now);
                    length.retarget(target.length, now, &MOVE);
                    self.slots.push(Slot {
                        key: target.key.clone(),
                        start: Course::new(target.start, now),
                        length,
                        fade: Course::new(1., now),
                        from: target.color,
                        to: target.color,
                        mix: Course::new(1., now),
                        leaving: false,
                    });
                }
            }
        }
        if instant {
            self.slots.retain(|slot| !slot.leaving);
            for slot in &mut self.slots {
                let target = targets
                    .iter()
                    .find(|t| t.key == slot.key)
                    .expect("kept slots have targets");
                slot.start = Course::new(target.start, now);
                slot.length = Course::new(target.length, now);
                slot.fade = Course::new(1., now);
                slot.from = target.color;
                slot.to = target.color;
                slot.mix = Course::new(1., now);
            }
        }
        // The order the rows give; what leaves keeps its place behind them.
        self.slots
            .sort_by_key(|slot| targets.iter().position(|t| t.key == slot.key).unwrap_or(usize::MAX));
    }

    /// The arcs at `now`, and whether any still moves. Arcs that have left are dropped.
    fn frame(&mut self, now: Instant) -> (Vec<Drawn>, bool) {
        let mut moving = false;
        self.slots.retain(|slot| {
            let gone = slot.leaving && !slot.length.at(now, &MOVE).1 && !slot.fade.at(now, &FADE).1;
            !gone
        });
        let drawn = self
            .slots
            .iter()
            .map(|slot| {
                let (start, a) = slot.start.at(now, &MOVE);
                let (length, b) = slot.length.at(now, &MOVE);
                let (fade, c) = slot.fade.at(now, &FADE);
                let (mix, d) = slot.mix.at(now, &FADE);
                moving |= a || b || c || d;
                let color = lerp(slot.from, slot.to, mix);
                Drawn {
                    start,
                    length,
                    color: color.opacity(color.a * fade),
                }
            })
            .collect();
        (drawn, moving)
    }
}

fn lerp(from: Hsla, to: Hsla, t: f32) -> Hsla {
    if t >= 1. {
        return to;
    }
    let (a, b): (Rgba, Rgba) = (from.into(), to.into());
    let mix = |a: f32, b: f32| a + (b - a) * t;
    Rgba {
        r: mix(a.r, b.r),
        g: mix(a.g, b.g),
        b: mix(a.b, b.b),
        a: mix(a.a, b.a),
    }
    .into()
}

/// The outline of one round-capped arc as a closed polygon, so a see-through arc is painted once with no overlap:
/// the outer edge from `start` to `start + length` (degrees), the end cap, the inner edge back, and the start cap.
/// Points are relative to the ring's centre, in px.
pub fn capsule(start: f32, length: f32) -> Vec<(f32, f32)> {
    let half = STROKE / 2.;
    let steps = ((length / 6.).ceil() as usize).max(1);
    let at = |degrees: f32, radius: f32| {
        let a = degrees.to_radians();
        (radius * a.cos(), radius * a.sin())
    };
    let cap = |degrees: f32, from_outer: bool| {
        let a = degrees.to_radians();
        let (radial, tangent) = ((a.cos(), a.sin()), (-a.sin(), a.cos()));
        let centre = (RADIUS * radial.0, RADIUS * radial.1);
        (1..8).map(move |i| {
            let phi = std::f32::consts::PI * i as f32 / 8.;
            // The end cap turns from the outer edge through the way ahead; the start cap from the inner edge back.
            let sign = if from_outer { 1. } else { -1. };
            (
                centre.0 + sign * half * (phi.cos() * radial.0 + phi.sin() * tangent.0),
                centre.1 + sign * half * (phi.cos() * radial.1 + phi.sin() * tangent.1),
            )
        })
    };
    let end = start + length;
    let mut points: Vec<(f32, f32)> = (0..=steps)
        .map(|i| at(start + length * i as f32 / steps as f32, RADIUS + half))
        .collect();
    points.extend(cap(end, true));
    points.extend(
        (0..=steps)
            .rev()
            .map(|i| at(start + length * i as f32 / steps as f32, RADIUS - half)),
    );
    points.extend(cap(start, false));
    points
}

/// [`crew_ring`]'s element: a 16 px canvas whose arcs ease to their targets, kept across frames by `id`.
pub struct CrewRing {
    id: ElementId,
    targets: Vec<Target>,
    /// How far the ring has turned (0 to 1).
    turn: f32,
}

impl CrewRing {
    fn turned(mut self, turn: f32) -> Self {
        self.turn = turn;
        self
    }
}

impl IntoElement for CrewRing {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for CrewRing {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let now = Instant::now();
        let instant = cx.reduce_motion();
        let targets = std::mem::take(&mut self.targets);
        let (drawn, moving) = window.with_element_state(id.unwrap(), |state: Option<RingState>, _| {
            let first = state.is_none();
            let mut state = state.unwrap_or_default();
            state.update(&targets, first, instant, now);
            (state.frame(now), state)
        });
        if moving {
            window.request_animation_frame();
        }
        let turn = if instant { 0. } else { self.turn * 360. };
        let mut element = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let centre = bounds.center();
                for arc in &drawn {
                    if arc.color.a <= 0.001 {
                        continue;
                    }
                    let points: Vec<_> = capsule(arc.start + turn, arc.length)
                        .into_iter()
                        .map(|(x, y)| centre + point(px(x), px(y)))
                        .collect();
                    let mut path = PathBuilder::fill();
                    path.add_polygon(&points, true);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, arc.color);
                    }
                }
            },
        )
        .flex_none()
        .size(px(SIZE))
        .into_any_element();
        (element.request_layout(window, cx), element)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: gpui_kit::Bounds<Pixels>,
        element: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: gpui_kit::Bounds<Pixels>,
        element: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circumference() -> f32 {
        std::f32::consts::TAU * RADIUS
    }

    /// The gap between arc `k`'s end and the next one's start, in px along the ring, past the caps.
    fn gap(arcs: &[(f32, f32)]) -> f32 {
        let (start, length) = arcs[0];
        let next = arcs[1].0;
        (next - start - length) / 360. * circumference() - STROKE
    }

    #[test]
    fn one_agent_is_one_long_arc_from_the_top() {
        let arcs = layout(1);
        assert_eq!(arcs.len(), 1);
        assert_eq!(arcs[0].0, -90.);
        assert!((arcs[0].1 - 259.2).abs() < 1e-3, "{:?}", arcs);
    }

    #[test]
    fn three_arcs_share_the_ring_with_even_gaps() {
        let arcs = layout(3);
        assert_eq!(arcs.len(), 3);
        assert_eq!(arcs.iter().map(|a| a.0).collect::<Vec<_>>(), vec![-90., 30., 150.]);
        assert!(arcs.windows(2).all(|w| w[0].1 == w[1].1));
        assert!((gap(&arcs) - GAP).abs() < 1e-3, "{}", gap(&arcs));
    }

    #[test]
    fn six_arcs_still_leave_their_gaps() {
        let arcs = layout(6);
        assert_eq!(arcs.len(), 6);
        assert!(arcs[0].1 > 0.);
        assert!((gap(&arcs) - GAP).abs() < 1e-3);
        assert!((arcs[5].0 - 210.).abs() < 1e-3);
    }

    #[test]
    fn past_six_the_ring_draws_six() {
        assert_eq!(layout(9), layout(6));
        let arcs: Vec<RingArc> = (0..9)
            .map(|k| RingArc {
                key: format!("a{k}").into(),
                mark: Mark::Running,
            })
            .collect();
        assert_eq!(live(&arcs).len(), MAX_ARCS);
        assert_eq!(layout(0), vec![]);
    }

    #[test]
    fn ended_agents_have_no_arc() {
        let arcs = [
            Mark::Running,
            Mark::Done,
            Mark::Needs,
            Mark::Failed,
            Mark::Stopped,
            Mark::Idle,
        ]
        .into_iter()
        .enumerate()
        .map(|(k, mark)| RingArc {
            key: format!("a{k}").into(),
            mark,
        })
        .collect::<Vec<_>>();
        let keys: Vec<_> = live(&arcs).iter().map(|arc| arc.key.to_string()).collect();
        assert_eq!(keys, ["a0", "a2", "a5"]);
    }

    #[test]
    fn each_state_wears_its_colour() {
        for palette in [Palette::solid_for(true), Palette::solid_for(false)] {
            assert_eq!(arc_color(Mark::Running, palette), Some(palette.foreground));
            assert_eq!(arc_color(Mark::Needs, palette), Some(palette.status_waiting));
            let queued = arc_color(Mark::Idle, palette).unwrap();
            assert!((queued.a - palette.text_3().a * 0.4).abs() < 1e-4);
            assert_eq!(
                (queued.h, queued.s, queued.l),
                (palette.text_3().h, palette.text_3().s, palette.text_3().l)
            );
            for ended in [Mark::Done, Mark::Failed, Mark::Stopped] {
                assert_eq!(arc_color(ended, palette), None);
            }
        }
    }

    fn target(key: &str, start: f32, length: f32) -> Target {
        Target {
            key: key.into(),
            start,
            length,
            color: Palette::solid_for(true).foreground,
        }
    }

    #[test]
    fn the_first_frame_lands_in_place_and_an_ending_arc_shrinks_away() {
        let now = Instant::now();
        let mut state = RingState::default();
        let three = relayout(vec![target("a", 0., 0.), target("b", 0., 0.), target("c", 0., 0.)]);
        state.update(&three, true, false, now);
        let (drawn, moving) = state.frame(now);
        assert!(!moving, "nothing moves when the session loads");
        assert_eq!(drawn.len(), 3);
        // "b" ends: it shrinks where it is while the others slide round.
        let two = relayout(vec![target("a", 0., 0.), target("c", 0., 0.)]);
        state.update(&two, false, false, now);
        let (drawn, moving) = state.frame(now + Duration::from_millis(50));
        assert!(moving);
        assert_eq!(drawn.len(), 3);
        let (drawn, moving) = state.frame(now + Duration::from_millis(400));
        assert!(!moving);
        assert_eq!(drawn.len(), 2, "the arc that left is gone");
        assert_eq!(drawn[1].start, layout(2)[1].0);
    }

    #[test]
    fn a_new_arc_grows_in_from_nothing() {
        let now = Instant::now();
        let mut state = RingState::default();
        state.update(&relayout(vec![target("a", 0., 0.)]), true, false, now);
        state.update(
            &relayout(vec![target("a", 0., 0.), target("b", 0., 0.)]),
            false,
            false,
            now,
        );
        let (drawn, _) = state.frame(now);
        assert_eq!(drawn[1].length, 0.);
        let (drawn, moving) = state.frame(now + UI_LONG);
        assert!(!moving);
        assert_eq!(drawn[1].length, layout(2)[1].1);
    }

    #[test]
    fn less_motion_lands_every_change_at_once() {
        let now = Instant::now();
        let mut state = RingState::default();
        state.update(
            &relayout(vec![target("a", 0., 0.), target("b", 0., 0.)]),
            true,
            true,
            now,
        );
        state.update(&relayout(vec![target("a", 0., 0.)]), false, true, now);
        let (drawn, moving) = state.frame(now);
        assert!(!moving);
        assert_eq!(drawn.len(), 1);
        assert_eq!((drawn[0].start, drawn[0].length), layout(1)[0]);
    }

    #[test]
    fn a_capsule_stays_within_the_stroke() {
        for (x, y) in capsule(-90., 100.) {
            let r = (x * x + y * y).sqrt();
            assert!(
                (RADIUS - STROKE / 2. - 1e-3..=RADIUS + STROKE / 2. + 1e-3).contains(&r),
                "{r}"
            );
        }
    }
}
