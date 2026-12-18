//! Interruptible folder transitions: a fold, a lift or a lit drop place, as a value from 0 to 1 that the sidebar adds
//! up as it draws. Each runs on a spring about as long as the duration it is given ([`motion::Spring::lasting`]), so a
//! change of mind keeps its speed. A value is a plain function of the time since its last change, so a box and the
//! total it sits in read the same clock in the same frame.

use std::time::{Duration, Instant};

use gpui_kit::{Animation, AnimationExt as _, AnyElement, Div, IntoElement, SharedString};

use crate::motion::{self, MotionState, Spring};

#[derive(Clone, Copy)]
pub struct Transition {
    state: MotionState<f32>,
    /// About how long the current motion takes: the frames asked for cover its settling.
    duration: Duration,
    generation: usize,
}

impl Default for Transition {
    fn default() -> Self {
        Self::settled(0.)
    }
}

impl Transition {
    pub fn settled(value: f32) -> Self {
        Self {
            state: MotionState::new(value, Instant::now()),
            duration: motion::UI,
            generation: 0,
        }
    }

    fn value(self, now: Instant) -> f32 {
        let mut state = self.state;
        state.sample(now).0
    }

    pub fn retarget(&mut self, to: f32, duration: Duration) {
        self.retarget_at(to, duration, Instant::now());
    }

    fn retarget_at(&mut self, to: f32, duration: Duration, now: Instant) {
        if self.state.target() == to {
            return;
        }
        self.state.set(to, Spring::lasting(duration), now);
        self.duration = duration;
        self.generation += 1;
    }

    /// The value now: for a box whose size the sidebar adds up as it draws (`session_tree::nest`), so the box and the
    /// total it sits in read the same clock.
    pub fn current(self) -> f32 {
        self.value(Instant::now())
    }

    pub fn visible(self) -> bool {
        self.state.target() > 0. || self.value(Instant::now()) > 0.
    }

    /// Whether the value is still on its way: [`draw`](Self::draw) animates it.
    pub fn moving(self) -> bool {
        self.moving_at(Instant::now())
    }

    fn moving_at(self, now: Instant) -> bool {
        let mut state = self.state;
        state.sample(now).1
    }

    pub fn draw(self, element: Div, id: String, apply: impl Fn(Div, f32) -> Div + 'static) -> AnyElement {
        let to = self.state.target();
        if !self.moving() {
            return apply(element, to).into_any_element();
        }
        // Frames while it settles: a spring of this length settles in about twice the duration.
        element
            .with_animation(
                (SharedString::from(id), self.generation),
                Animation::new(self.duration * 2),
                move |element, delta| {
                    // GPUI sends the endpoint immediately when the person requests reduced motion.
                    apply(element, if delta >= 1. { to } else { self.value(Instant::now()) })
                },
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reversing_preserves_position_and_finishes_at_the_new_target() {
        let mut transition = Transition::settled(0.);
        let start = Instant::now();
        transition.retarget_at(1., motion::UI, start);
        let reverse = start + motion::UI / 2;
        let before = transition.value(reverse);
        assert!(before > 0. && before < 1.);
        transition.retarget_at(0., motion::UI, reverse);
        assert!((transition.value(reverse) - before).abs() < 0.0001);
        assert_eq!(transition.value(reverse + motion::UI * 4), 0., "settles exactly");
    }

    #[test]
    fn a_transition_moves_only_until_it_settles() {
        let mut transition = Transition::settled(1.);
        let start = Instant::now();
        assert!(!transition.moving_at(start));
        transition.retarget_at(0., motion::UI_LONG, start);
        assert!(transition.moving_at(start + motion::UI_LONG / 2));
        assert!(!transition.moving_at(start + motion::UI_LONG * 4));
    }

    #[test]
    fn repeated_target_does_not_restart_motion() {
        let mut transition = Transition::settled(1.);
        let start = Instant::now();
        transition.retarget_at(0., motion::UI_LONG, start);
        transition.retarget_at(0., motion::UI_LONG, start + motion::UI_LONG / 2);
        assert_eq!(transition.generation, 1);
        assert_eq!(transition.value(start + motion::UI_LONG * 4), 0.);
    }
}
