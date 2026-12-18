//! The one state machine under every moving value: where a value is, how fast it moves, and where it goes. A spring
//! keeps its speed when its target changes, so a change of mind decelerates and turns around instead of starting
//! over. An eased value turns around from where it is, on a new curve. Each sample is a plain function of the time
//! since the last one, so the frame rate never changes the path.
//!
//! The springs are stepped with GPUI's exact solver (`SpringConfig::step`), not integrated frame by frame.

use std::time::{Duration, Instant};

use gpui_kit::{Hsla, Pixels, Point, Rgba, Size, SpringConfig, SpringState, point, px, size};

/// A spring, in SwiftUI's terms: `response` is the time one swing would take with no damping (the scale the motion
/// is felt at), `damping` the damping ratio. 1.0 is critically damped: it arrives as fast as it can with no
/// overshoot. Below 1.0 it passes its target and comes back.
///
/// A critically damped spring is about 90% of the way at 0.62 × `response`, and settled at about 1.1 ×.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub response: f32,
    pub damping: f32,
}

impl Spring {
    /// A critically damped spring with this response, in seconds.
    pub const fn new(response: f32) -> Self {
        Self { response, damping: 1. }
    }

    /// The damping ratio: 1.0 (the default) never overshoots, 0.7 overshoots by about 5%.
    pub const fn damping(mut self, ratio: f32) -> Self {
        self.damping = ratio;
        self
    }

    fn config(self) -> SpringConfig {
        let frequency = std::f32::consts::TAU / self.response;
        SpringConfig::new(frequency * frequency, 2. * self.damping * frequency, 1.)
    }

    fn frequency(self) -> f32 {
        std::f32::consts::TAU / self.response
    }
}

/// How a value moves to a new target: a [`Spring`] (the default for anything that can be interrupted), or an eased
/// curve over a fixed time, for the few things that must end on a clock.
#[derive(Clone, Copy, Debug)]
pub enum Motion {
    Spring(Spring),
    Ease { duration: Duration, easing: fn(f32) -> f32 },
}

impl Motion {
    pub const fn ease(duration: Duration, easing: fn(f32) -> f32) -> Self {
        Self::Ease { duration, easing }
    }
}

impl From<Spring> for Motion {
    fn from(spring: Spring) -> Self {
        Self::Spring(spring)
    }
}

/// A value that can move: up to four `f32` channels. Colors move in premultiplied RGBA, so a fade from transparent
/// to a color never passes through grey.
pub trait Animatable: Copy + PartialEq + 'static {
    /// The finest step worth drawing, in this type's units: a value this close to its target has arrived.
    const EPSILON: f32;
    fn to_channels(self) -> [f32; 4];
    fn from_channels(channels: [f32; 4]) -> Self;
}

impl Animatable for f32 {
    const EPSILON: f32 = 0.001;
    fn to_channels(self) -> [f32; 4] {
        [self, 0., 0., 0.]
    }
    fn from_channels(c: [f32; 4]) -> Self {
        c[0]
    }
}

impl Animatable for Pixels {
    const EPSILON: f32 = 0.1;
    fn to_channels(self) -> [f32; 4] {
        [f32::from(self), 0., 0., 0.]
    }
    fn from_channels(c: [f32; 4]) -> Self {
        px(c[0])
    }
}

impl Animatable for Point<Pixels> {
    const EPSILON: f32 = 0.1;
    fn to_channels(self) -> [f32; 4] {
        [f32::from(self.x), f32::from(self.y), 0., 0.]
    }
    fn from_channels(c: [f32; 4]) -> Self {
        point(px(c[0]), px(c[1]))
    }
}

impl Animatable for Size<Pixels> {
    const EPSILON: f32 = 0.1;
    fn to_channels(self) -> [f32; 4] {
        [f32::from(self.width), f32::from(self.height), 0., 0.]
    }
    fn from_channels(c: [f32; 4]) -> Self {
        size(px(c[0]), px(c[1]))
    }
}

impl Animatable for Hsla {
    const EPSILON: f32 = 0.002;
    fn to_channels(self) -> [f32; 4] {
        let rgba = Rgba::from(self);
        [rgba.r * rgba.a, rgba.g * rgba.a, rgba.b * rgba.a, rgba.a]
    }
    fn from_channels(c: [f32; 4]) -> Self {
        let a = c[3].clamp(0., 1.);
        if a <= f32::EPSILON {
            return Hsla::transparent_black();
        }
        let channel = |v: f32| (v / a).clamp(0., 1.);
        Hsla::from(Rgba {
            r: channel(c[0]),
            g: channel(c[1]),
            b: channel(c[2]),
            a,
        })
    }
}

/// Where one value is, and where it goes. Keep one per moving thing (GPUI element state, or a view's field) and
/// [`sample`](Self::sample) it once per frame it is drawn.
#[derive(Clone, Copy, Debug)]
pub struct MotionState<T: Animatable> {
    /// Position and speed, per channel, as of `at`.
    position: [f32; 4],
    velocity: [f32; 4],
    at: Instant,
    target: T,
    /// When the motion toward `target` begins (later than `at` while a delay holds it).
    start: Instant,
    /// Where an eased motion started, and the motion itself.
    from: [f32; 4],
    motion: Motion,
    moving: bool,
}

impl<T: Animatable> MotionState<T> {
    /// A value at rest.
    pub fn new(value: T, now: Instant) -> Self {
        Self {
            position: value.to_channels(),
            velocity: [0.; 4],
            at: now,
            target: value,
            start: now,
            from: value.to_channels(),
            motion: Motion::Spring(Spring::new(0.25)),
            moving: false,
        }
    }

    pub fn target(&self) -> T {
        self.target
    }

    /// Whether the value is still on its way (or waiting out a delay).
    pub fn is_moving(&self) -> bool {
        self.moving
    }

    /// Head for `target` from where the value is at `now`, keeping its speed. The same target again changes nothing,
    /// except that a later change uses `motion`.
    pub fn set(&mut self, target: T, motion: impl Into<Motion>, now: Instant) {
        self.set_after(target, motion, now, Duration::ZERO);
    }

    /// [`set`](Self::set), starting `delay` after `now`: the value holds where it is until then.
    pub fn set_after(&mut self, target: T, motion: impl Into<Motion>, now: Instant, delay: Duration) {
        let motion = motion.into();
        if target == self.target {
            self.motion = motion;
            return;
        }
        self.advance(now);
        self.target = target;
        self.motion = motion;
        self.from = self.position;
        self.start = now + delay;
        self.moving = true;
    }

    /// Move the value by `by` at `now`, keeping its target and speed: a box whose layout moved is put back where it
    /// was drawn, and glides on from there.
    // The four channels move side by side: one index reads them all.
    #[allow(clippy::needless_range_loop)]
    pub fn shift(&mut self, by: T, now: Instant) {
        self.advance(now);
        let by = by.to_channels();
        for i in 0..4 {
            self.position[i] += by[i];
            self.from[i] = self.position[i];
        }
        self.at = now;
        self.start = self.start.min(now);
        self.moving = true;
    }

    /// Put the value at `value`, at rest: under reduced motion, or for a value the person drags.
    pub fn jump(&mut self, value: T, now: Instant) {
        *self = Self {
            motion: self.motion,
            ..Self::new(value, now)
        };
    }

    /// The value at `now`, and whether it still moves. Call it with a clock that never goes back.
    pub fn sample(&mut self, now: Instant) -> (T, bool) {
        self.advance(now);
        (T::from_channels(self.position), self.moving)
    }

    /// Move the stored position and speed on to `now`.
    #[allow(clippy::needless_range_loop)]
    fn advance(&mut self, now: Instant) {
        if !self.moving || now <= self.at {
            return;
        }
        let target = self.target.to_channels();
        if now <= self.start {
            // Still waiting out the delay: hold.
            self.at = now;
            return;
        }
        let from = self.at.max(self.start);
        match self.motion {
            Motion::Spring(spring) => {
                let config = spring.config();
                let dt = now.saturating_duration_since(from).as_secs_f32() / super::slow_motion();
                let mut settled = true;
                for i in 0..4 {
                    let travel = (self.from[i] - target[i]).abs();
                    // Settle relative to the distance travelled, capped at a quarter of a unit: a 300 px glide
                    // need not crawl its last tenth of a pixel, and a short move still lands exactly.
                    let epsilon = (travel * 0.002).clamp(T::EPSILON * 0.1, T::EPSILON.max(0.25)).max(1e-5);
                    let state = config.step(
                        SpringState {
                            position: self.position[i],
                            velocity: self.velocity[i],
                        },
                        target[i],
                        dt,
                    );
                    self.position[i] = state.position;
                    self.velocity[i] = state.velocity;
                    let near = (state.position - target[i]).abs() <= epsilon;
                    let slow = state.velocity.abs() <= epsilon * spring.frequency();
                    settled &= near && slow;
                }
                if settled {
                    self.rest(target);
                }
            }
            Motion::Ease { duration, easing } => {
                let duration = duration.mul_f32(super::slow_motion());
                let elapsed = now.saturating_duration_since(self.start);
                if duration.is_zero() || elapsed >= duration {
                    self.rest(target);
                } else {
                    let t = elapsed.as_secs_f32() / duration.as_secs_f32();
                    let eased = easing(t);
                    let dt = now.saturating_duration_since(from).as_secs_f32().max(1e-4);
                    for i in 0..4 {
                        let next = self.from[i] + (target[i] - self.from[i]) * eased;
                        self.velocity[i] = (next - self.position[i]) / dt;
                        self.position[i] = next;
                    }
                }
            }
        }
        self.at = now;
    }

    fn rest(&mut self, target: [f32; 4]) {
        self.position = target;
        self.velocity = [0.; 4];
        self.moving = false;
    }

    /// Advance as GPUI draws: jump under reduced motion, else move on to `now`. Returns the value and whether to ask
    /// for another frame.
    pub fn sample_or_jump(&mut self, now: Instant, reduced: bool) -> (T, bool) {
        if reduced && self.moving {
            self.jump(self.target, now);
        }
        self.sample(now)
    }

    /// The speed per channel, in units a second (for tests and for handing a gesture's speed on).
    pub fn velocity(&self) -> [f32; 4] {
        self.velocity
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UI: Spring = Spring::new(0.25);
    const BOUNCY: Spring = Spring::new(0.4).damping(0.6);

    fn run(state: &mut MotionState<f32>, start: Instant, until: Duration) -> Vec<f32> {
        let mut values = Vec::new();
        let mut t = Duration::ZERO;
        while t <= until {
            values.push(state.sample(start + t).0);
            t += Duration::from_millis(8);
        }
        values
    }

    #[test]
    fn a_spring_settles_exactly_on_its_target_and_stops_moving() {
        let start = Instant::now();
        let mut state = MotionState::new(0f32, start);
        state.set(1., UI, start);
        let (mid, moving) = state.sample(start + Duration::from_millis(80));
        assert!(moving && mid > 0.2 && mid < 1.);
        let (end, moving) = state.sample(start + Duration::from_millis(400));
        assert_eq!((end, moving), (1., false));
        // Critically damped: never past the target on the way.
        let mut state = MotionState::new(0f32, start);
        state.set(1., UI, start);
        assert!(
            run(&mut state, start, Duration::from_millis(400))
                .iter()
                .all(|v| *v <= 1.)
        );
    }

    #[test]
    fn a_bouncy_spring_overshoots_then_settles() {
        let start = Instant::now();
        let mut state = MotionState::new(0f32, start);
        state.set(1., BOUNCY, start);
        let values = run(&mut state, start, Duration::from_millis(1500));
        assert!(values.iter().any(|v| *v > 1.02), "passes its target");
        assert_eq!(state.sample(start + Duration::from_secs(2)), (1., false));
    }

    #[test]
    fn retargeting_keeps_position_and_velocity() {
        let start = Instant::now();
        let mut state = MotionState::new(0f32, start);
        state.set(1., UI, start);
        let half = start + Duration::from_millis(60);
        let (at, _) = state.sample(half);
        let speed = state.velocity()[0];
        assert!(speed > 1., "moving up fast");
        state.set(0., UI, half);
        let (same, moving) = state.sample(half);
        assert_eq!(same, at, "turns around from where it is");
        assert!(moving);
        assert_eq!(state.velocity()[0], speed, "with the speed it had");
        // So it keeps rising for a moment before it comes back: no kink.
        let (later, _) = state.sample(half + Duration::from_millis(16));
        assert!(later > at);
        assert_eq!(state.sample(half + Duration::from_secs(1)), (0., false));
    }

    #[test]
    fn an_eased_value_turns_around_from_where_it_is_and_ends_on_time() {
        let start = Instant::now();
        let linear = Motion::ease(Duration::from_millis(100), |t| t);
        let mut state = MotionState::new(0f32, start);
        state.set(1., linear, start);
        let half = start + Duration::from_millis(50);
        assert!((state.sample(half).0 - 0.5).abs() < 1e-3);
        state.set(0., linear, half);
        assert!((state.sample(half).0 - 0.5).abs() < 1e-3);
        assert_eq!(state.sample(half + Duration::from_millis(100)), (0., false));
    }

    #[test]
    fn the_same_target_again_does_not_restart() {
        let start = Instant::now();
        let mut state = MotionState::new(0f32, start);
        state.set(1., UI, start);
        let a = state.sample(start + Duration::from_millis(50)).0;
        state.set(1., UI, start + Duration::from_millis(50));
        let mut fresh = MotionState::new(0f32, start);
        fresh.set(1., UI, start);
        fresh.sample(start + Duration::from_millis(50));
        assert_eq!(
            state.sample(start + Duration::from_millis(90)),
            fresh.sample(start + Duration::from_millis(90))
        );
        assert!(a > 0.);
    }

    #[test]
    fn a_delay_holds_the_value_then_moves() {
        let start = Instant::now();
        let mut state = MotionState::new(0f32, start);
        state.set_after(1., UI, start, Duration::from_millis(100));
        assert_eq!(state.sample(start + Duration::from_millis(90)), (0., true));
        let (value, moving) = state.sample(start + Duration::from_millis(150));
        assert!(moving && value > 0.);
    }

    #[test]
    fn reduced_motion_jumps_to_the_target() {
        let start = Instant::now();
        let mut state = MotionState::new(0f32, start);
        state.set(1., UI, start);
        assert_eq!(state.sample_or_jump(start, true), (1., false));
    }

    #[test]
    fn the_frame_rate_does_not_change_the_path() {
        let start = Instant::now();
        let mut coarse = MotionState::new(0f32, start);
        let mut fine = MotionState::new(0f32, start);
        coarse.set(100., UI, start);
        fine.set(100., UI, start);
        for ms in 1..=100 {
            fine.sample(start + Duration::from_millis(ms));
        }
        let (a, _) = coarse.sample(start + Duration::from_millis(100));
        let (b, _) = fine.sample(start + Duration::from_millis(100));
        assert!((a - b).abs() < 1e-2);
    }

    #[test]
    fn a_color_fades_in_from_transparent_without_going_grey() {
        let start = Instant::now();
        let white = gpui_kit::hsla(0., 0., 1., 1.);
        let mut state = MotionState::new(Hsla::transparent_black(), start);
        state.set(white, UI, start);
        let (mid, _) = state.sample(start + Duration::from_millis(60));
        assert!(mid.a > 0.05 && mid.a < 1.);
        assert!(mid.l > 0.99, "a half-faded white is still white, not grey: {mid:?}");
    }
}
