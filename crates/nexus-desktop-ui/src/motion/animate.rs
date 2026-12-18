//! Any property, interruptible: draw an element at a value that moves toward `target`, kept across frames by `id`.
//!
//! ```ignore
//! use nexus_desktop_ui::motion::{self, AnimateExt as _, spring};
//!
//! // A chevron that turns as its group folds. A change of mind turns it back from where it is, at the speed it had.
//! chevron.animate("chevron", if open { 90f32 } else { 0. }, spring::UI, |icon, deg| icon.rotate(deg));
//!
//! // A card that arrives: it starts transparent and 8 px low, and springs into place.
//! card.animate("card-in", 1f32, spring::POP, |card, t| card.opacity(t).relative().top(px(8. * (1. - t))))
//!     .from(0.);
//!
//! // The fifth row of a list, arriving a little after the fourth.
//! row.animate(("row-in", ix), 1f32, spring::UI, |row, t| row.opacity(t)).from(0.).delay(motion::stagger(ix));
//!
//! // A fill colour following a state, in premultiplied RGBA.
//! tab.animate("tab-fill", if selected { palette.selected } else { palette.transparent() }, spring::UI,
//!     |tab, fill| tab.bg(fill));
//! ```
//!
//! A first draw sits at its target, or at `from` when given, so what loads with a view does not move. Frames are
//! asked for only while the value moves. Reduced motion puts it at its target at once.

use std::time::Duration;

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels,
    Window,
};

use super::value::{Animatable, Motion, MotionState};

pub trait AnimateExt: IntoElement + Sized + 'static {
    /// Draw this element at a value moving toward `target` with `motion` (a [`super::Spring`] or an eased curve).
    fn animate<T: Animatable, R: IntoElement + 'static>(
        self,
        id: impl Into<ElementId>,
        target: T,
        motion: impl Into<Motion>,
        draw: impl FnOnce(Self, T) -> R + 'static,
    ) -> Animated<Self, T, R> {
        Animated {
            id: id.into(),
            element: Some(self),
            target,
            motion: motion.into(),
            from: None,
            delay: Duration::ZERO,
            draw: Some(Box::new(draw)),
        }
    }
}

impl<E: IntoElement + 'static> AnimateExt for E {}

/// [`AnimateExt::animate`]'s element.
pub struct Animated<E, T, R> {
    id: ElementId,
    element: Option<E>,
    target: T,
    motion: Motion,
    from: Option<T>,
    delay: Duration,
    draw: Option<Box<dyn FnOnce(E, T) -> R>>,
}

impl<E, T: Animatable, R> Animated<E, T, R> {
    /// Start a newly drawn element at `from`, so it moves to its target as it appears.
    pub fn from(mut self, from: T) -> Self {
        self.from = Some(from);
        self
    }

    /// Wait this long before a change starts to move (a staggered list).
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

/// Read and advance the value kept under `id`: the shared step of every element in this module. Returns the value
/// to draw and asks for a frame while it moves.
pub(super) fn step<T: Animatable>(
    id: &GlobalElementId,
    target: T,
    motion: Motion,
    from: Option<T>,
    delay: Duration,
    window: &mut Window,
    cx: &mut App,
) -> T {
    let now = cx.background_executor().now();
    let reduced = cx.reduce_motion();
    let (value, moving) = window.with_element_state(id, |state: Option<MotionState<T>>, _| {
        let mut state = state.unwrap_or_else(|| MotionState::new(from.unwrap_or(target), now));
        state.set_after(target, motion, now, delay);
        (state.sample_or_jump(now, reduced), state)
    });
    if moving {
        window.request_animation_frame();
    }
    value
}

impl<E: IntoElement + 'static, T: Animatable, R: IntoElement + 'static> IntoElement for Animated<E, T, R> {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl<E: IntoElement + 'static, T: Animatable, R: IntoElement + 'static> Element for Animated<E, T, R> {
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
        let value = step(id.unwrap(), self.target, self.motion, self.from, self.delay, window, cx);
        let element = self.element.take().expect("laid out once");
        let draw = self.draw.take().expect("laid out once");
        let mut element = draw(element, value).into_any_element();
        (element.request_layout(window, cx), element)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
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
        _: Bounds<Pixels>,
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
    use crate::motion::spring;
    use gpui_kit::{
        Context, InteractiveElement as _, ParentElement as _, Render, Styled as _, TestAppContext, div, px,
    };

    struct Bar {
        wide: bool,
    }

    impl Render for Bar {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let target = if self.wide { 200f32 } else { 100. };
            div()
                .w(px(400.))
                .child(
                    div()
                        .h(px(10.))
                        .debug_selector(|| "bar".into())
                        .animate("bar", target, spring::UI, |bar, w| bar.w(px(w))),
                )
        }
    }

    fn width(cx: &mut gpui_kit::VisualTestContext) -> f32 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        f32::from(cx.debug_bounds("bar").unwrap().size.width)
    }

    /// Whether the window has a frame asked for: run the frame callbacks and count them.
    fn asks_for_a_frame(cx: &mut gpui_kit::VisualTestContext) -> bool {
        cx.update(|window, cx| window.simulate_next_frame(cx)) > 0
    }

    #[gpui_kit::test]
    fn a_value_moves_on_the_clock_and_asks_for_frames_only_while_it_moves(cx: &mut TestAppContext) {
        let (bar, cx) = cx.add_window_view(|_, _| Bar { wide: false });
        assert_eq!(width(cx), 100., "a first draw sits at its target");
        assert!(!asks_for_a_frame(cx), "nothing moves at rest");
        bar.update(cx, |bar, cx| {
            bar.wide = true;
            cx.notify();
        });
        assert_eq!(width(cx), 100., "starts from where it was");
        assert!(asks_for_a_frame(cx));
        cx.executor().advance_clock(Duration::from_millis(80));
        let mid = width(cx);
        assert!(mid > 110. && mid < 200., "{mid}");
        cx.executor().advance_clock(Duration::from_secs(1));
        assert_eq!(width(cx), 200.);
        asks_for_a_frame(cx);
        width(cx);
        assert!(!asks_for_a_frame(cx), "settled: no more frames");
    }

    #[gpui_kit::test]
    fn reduced_motion_draws_the_target_at_once(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (bar, cx) = cx.add_window_view(|_, _| Bar { wide: false });
        width(cx);
        bar.update(cx, |bar, cx| {
            bar.wide = true;
            cx.notify();
        });
        assert_eq!(width(cx), 200.);
        assert!(!asks_for_a_frame(cx));
    }
}
