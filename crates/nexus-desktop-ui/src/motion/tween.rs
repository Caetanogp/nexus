//! A value that moves toward a target and can turn around on the way, timed by a duration: a chevron that rotates when
//! a group folds, a fill that follows the pointer, a panel's height. It is [`AnimateExt::animate`] with a spring that
//! has all but arrived after the duration ([`Spring::lasting`]), so a change of mind keeps its speed instead of
//! starting a new curve. New code names a spring from [`super::spring`] and calls `animate` directly.
//!
//! A first draw sits at its target (or at `from`, when given), so a row that loads with the page does not move.
//! Frames are asked for only while the value moves.

use std::time::Duration;

use gpui_kit::{ElementId, IntoElement};

use super::animate::{AnimateExt, Animated};
use super::value::{Motion, Spring};

/// How a [`TweenExt::with_tween`] moves: about how long it takes, and (for a zero duration) that it jumps.
#[derive(Clone, Copy)]
pub struct Tween {
    pub duration: Duration,
    /// Kept for the callers that name a curve. The value moves on a spring of the same length.
    pub easing: fn(f32) -> f32,
    /// Where a newly drawn element starts, instead of at its target: something that should arrive.
    pub from: Option<f32>,
}

impl Tween {
    pub const fn new(duration: Duration, easing: fn(f32) -> f32) -> Self {
        Self {
            duration,
            easing,
            from: None,
        }
    }

    /// Start a newly drawn element at `from`, so it moves to its target as it appears.
    pub const fn from(mut self, from: f32) -> Self {
        self.from = Some(from);
        self
    }

    /// The motion this tween stands for: a spring of the same length, or a jump for a zero duration (a drag).
    pub fn motion(self) -> Motion {
        if self.duration.is_zero() {
            Motion::ease(Duration::ZERO, |t| t)
        } else {
            Spring::lasting(self.duration).into()
        }
    }
}

pub trait TweenExt: IntoElement + Sized + 'static {
    /// Draw this element at a value moving toward `target`, kept across frames by `id`.
    fn with_tween(
        self,
        id: impl Into<ElementId>,
        target: f32,
        tween: Tween,
        animator: impl FnOnce(Self, f32) -> Self + 'static,
    ) -> Animated<Self, f32, Self> {
        let animated = self.animate(id, target, tween.motion(), animator);
        match tween.from {
            Some(from) => animated.from(from),
            None => animated,
        }
    }
}

impl<E: IntoElement + 'static> TweenExt for E {}
