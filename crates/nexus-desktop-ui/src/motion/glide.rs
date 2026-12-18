//! Layout animation. GPUI lays a frame out from scratch, so a box whose place or size changed is drawn there at
//! once: a row inserted above pushes every row under it down in one frame. These two elements remember what they
//! drew last and spring from it (the FLIP technique: First, Last, Invert, Play).
//!
//! - [`glide`]: a box whose position changed glides there from where it was. GPUI has no paint transforms, so it
//!   draws its content offset by the difference (`Window::with_element_offset`, as a scroll container does) and
//!   springs the offset to zero. Hitboxes move with it.
//! - [`fit`]: a box whose content changed height springs to the new height, its content clipped while it moves.
//!
//! ```ignore
//! // Rows that glide when one is inserted or removed above them.
//! list.children(rows.iter().map(|row| motion::glide(("row", row.id), render_row(row))));
//!
//! // A composer that grows a line at a time instead of jumping.
//! motion::fit("composer-box", input)
//! ```
//!
//! A place is measured without the scroll offsets around it, so scrolling never glides. A frame in which the window
//! changed size moves nothing either: the whole layout follows the window, and a resize should not wobble. A box that
//! moves frame after frame follows something that already animates (a group folding above it), so it follows its
//! layout at once instead of trailing behind. First draws sit still, and reduced motion moves nothing.

use gpui_kit::{
    AnyElement, App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, ParentElement as _, Pixels, Point, Size, Style, Styled as _, Window, point, px,
};

use super::spring;
use super::value::{Motion, MotionState};

/// A box that glides to its new place when the layout moves it, on [`spring::PANEL`].
pub fn glide(id: impl Into<ElementId>, child: impl IntoElement) -> Glide {
    Glide {
        id: id.into(),
        child: Some(child.into_any_element()),
        motion: spring::PANEL.into(),
    }
}

pub struct Glide {
    id: ElementId,
    child: Option<AnyElement>,
    motion: Motion,
}

impl Glide {
    /// Glide on another spring or curve.
    pub fn motion(mut self, motion: impl Into<Motion>) -> Self {
        self.motion = motion.into();
        self
    }
}

/// Where a glide drew last, and its offset from where the layout puts it now.
struct Placed {
    place: Point<Pixels>,
    viewport: Size<Pixels>,
    offset: MotionState<Point<Pixels>>,
    /// When the layout last moved it.
    moved_at: Option<std::time::Instant>,
}

/// A box moved again within this time of its last move follows an animation around it, not a jump in the layout.
const FOLLOWING: std::time::Duration = std::time::Duration::from_millis(50);

/// The offset a box should be drawn at, given where it was laid out last and now: a jump in the layout becomes an
/// offset that springs back to zero. Pure, for tests.
fn placed(
    before: Option<Placed>,
    place: Point<Pixels>,
    viewport: Size<Pixels>,
    motion: Motion,
    now: std::time::Instant,
    reduced: bool,
) -> (Placed, Point<Pixels>, bool) {
    let zero = point(px(0.), px(0.));
    let mut placed = before.unwrap_or(Placed {
        place,
        viewport,
        offset: MotionState::new(zero, now),
        moved_at: None,
    });
    let moved = placed.place != place;
    let resized = placed.viewport != viewport;
    let following = placed
        .moved_at
        .is_some_and(|at| now.saturating_duration_since(at) < FOLLOWING);
    placed.offset.set(zero, motion, now);
    if moved && following {
        placed.offset.jump(zero, now);
    } else if moved && !resized && !reduced {
        placed.offset.shift(placed.place - place, now);
    }
    if moved {
        placed.moved_at = Some(now);
    }
    placed.place = place;
    placed.viewport = viewport;
    let (offset, moving) = placed.offset.sample_or_jump(now, reduced);
    (placed, offset, moving)
}

impl IntoElement for Glide {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Glide {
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
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let mut child = self.child.take().expect("laid out once");
        (child.request_layout(window, cx), child)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = cx.background_executor().now();
        let reduced = cx.reduce_motion();
        // The place in the layout alone: the offsets around it (scrolling) are not a move.
        let place = bounds.origin - window.element_offset();
        let viewport = window.viewport_size();
        let motion = self.motion;
        let (offset, moving) = window.with_element_state(id.unwrap(), |before: Option<Placed>, _| {
            let (after, offset, moving) = placed(before, place, viewport, motion, now, reduced);
            ((offset, moving), after)
        });
        if moving {
            window.request_animation_frame();
        }
        window.with_element_offset(offset, |window| child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}

/// A box that springs to its content's height when the content grows or shrinks, on [`spring::PANEL`]. It fills its
/// parent's width.
pub fn fit(id: impl Into<ElementId>, content: impl IntoElement) -> Fit {
    Fit {
        id: id.into(),
        content: Some(content.into_any_element()),
        motion: spring::PANEL.into(),
        child: None,
    }
}

pub struct Fit {
    id: ElementId,
    content: Option<AnyElement>,
    motion: Motion,
    child: Option<(AnyElement, LayoutId)>,
}

impl Fit {
    pub fn motion(mut self, motion: impl Into<Motion>) -> Self {
        self.motion = motion.into();
        self
    }
}

/// A fit's drawn height, moving toward its content's last measured one.
struct Fitted {
    height: MotionState<Pixels>,
}

impl IntoElement for Fit {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Fit {
    /// The height drawn this frame, when one was measured before.
    type RequestLayoutState = Option<Pixels>;
    /// Whether the content is clipped this frame.
    type PrepaintState = bool;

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
    ) -> (LayoutId, Option<Pixels>) {
        let now = cx.background_executor().now();
        let reduced = cx.reduce_motion();
        // Nothing is kept before the first measure.
        let drawn = window.with_element_state(id.unwrap(), |state: Option<Option<Fitted>>, _| match state.flatten() {
            None => (None, None),
            Some(mut state) => {
                let (height, moving) = state.height.sample_or_jump(now, reduced);
                ((Some((height, moving))), Some(state))
            }
        });
        if drawn.is_some_and(|(_, moving)| moving) {
            window.request_animation_frame();
        }
        // The content keeps its own height inside the box, however tall the box is now.
        let mut child = gpui_kit::div()
            .w_full()
            .flex_none()
            .child(self.content.take().expect("laid out once"))
            .into_any_element();
        let child_layout = child.request_layout(window, cx);
        let mut style = Style::default();
        style.size.width = gpui_kit::relative(1.).into();
        style.flex_shrink = 0.;
        style.display = gpui_kit::Display::Flex;
        style.flex_direction = gpui_kit::FlexDirection::Column;
        // At rest too, the box keeps the height it drew: content that changes this frame is measured below and
        // springs from there next frame, never a jump and back.
        if let Some((height, _)) = drawn {
            style.size.height = height.into();
        }
        let layout = window.request_layout(style, Some(child_layout), cx);
        self.child = Some((child, child_layout));
        (layout, drawn.map(|(height, _)| height))
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        drawn: &mut Option<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let (child, layout) = self.child.as_mut().expect("laid out");
        let measured = window.layout_bounds(*layout).size.height;
        let now = cx.background_executor().now();
        let motion = self.motion;
        let changed = window.with_element_state(id.unwrap(), |state: Option<Option<Fitted>>, _| {
            let mut state = state.flatten().unwrap_or(Fitted {
                height: MotionState::new(measured, now),
            });
            let changed = state.height.target() != measured;
            state.height.set(measured, motion, now);
            (changed, Some(state))
        });
        if changed {
            window.request_animation_frame();
        }
        // Clip while the box and its content differ: growing, shrinking, or the frame a change was measured in.
        let clip = drawn.is_some_and(|drawn| (drawn - measured).abs() > px(0.5));
        let mask = clip.then_some(ContentMask { bounds });
        window.with_content_mask(mask, |window| child.prepaint(window, cx));
        clip
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Option<Pixels>,
        clip: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (child, _) = self.child.as_mut().expect("laid out");
        let mask = clip.then_some(ContentMask { bounds });
        window.with_content_mask(mask, |window| child.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Context, InteractiveElement as _, Render, TestAppContext, div, size};
    use std::time::{Duration, Instant};

    #[test]
    fn a_move_in_the_layout_becomes_an_offset_that_springs_home() {
        let now = Instant::now();
        let viewport = size(px(800.), px(600.));
        let motion: Motion = spring::PANEL.into();
        let (state, offset, moving) = placed(None, point(px(0.), px(100.)), viewport, motion, now, false);
        assert_eq!(
            (offset, moving),
            (point(px(0.), px(0.)), false),
            "a first draw sits still"
        );
        // A row inserted above pushed it 30 px down: drawn where it was, then gliding.
        let (state, offset, moving) = placed(Some(state), point(px(0.), px(130.)), viewport, motion, now, false);
        assert_eq!((offset, moving), (point(px(0.), px(-30.)), true));
        let later = now + Duration::from_secs(1);
        let (_, offset, moving) = placed(Some(state), point(px(0.), px(130.)), viewport, motion, later, false);
        assert_eq!((offset, moving), (point(px(0.), px(0.)), false));
    }

    #[test]
    fn a_resize_or_reduced_motion_moves_nothing() {
        let now = Instant::now();
        let motion: Motion = spring::PANEL.into();
        let (state, ..) = placed(
            None,
            point(px(0.), px(0.)),
            size(px(800.), px(600.)),
            motion,
            now,
            false,
        );
        let (state, offset, _) = placed(
            Some(state),
            point(px(40.), px(0.)),
            size(px(900.), px(600.)),
            motion,
            now,
            false,
        );
        assert_eq!(
            offset,
            point(px(0.), px(0.)),
            "the window grew: the layout follows it at once"
        );
        let (_, offset, moving) = placed(
            Some(state),
            point(px(0.), px(0.)),
            size(px(900.), px(600.)),
            motion,
            now,
            true,
        );
        assert_eq!((offset, moving), (point(px(0.), px(0.)), false));
    }

    #[test]
    fn a_second_move_mid_glide_keeps_going_from_where_it_is() {
        let now = Instant::now();
        let viewport = size(px(800.), px(600.));
        let motion: Motion = spring::PANEL.into();
        let (state, ..) = placed(None, point(px(0.), px(0.)), viewport, motion, now, false);
        let (state, ..) = placed(Some(state), point(px(0.), px(30.)), viewport, motion, now, false);
        let mid = now + Duration::from_millis(100);
        let (state, before, _) = placed(Some(state), point(px(0.), px(30.)), viewport, motion, mid, false);
        // Moved again, 30 px further: drawn at the same spot on screen as a moment ago.
        let (_, after, moving) = placed(Some(state), point(px(0.), px(60.)), viewport, motion, mid, false);
        assert!(moving);
        assert_eq!(after.y, before.y - px(30.));
    }

    #[test]
    fn a_box_moved_frame_after_frame_follows_its_layout() {
        let now = Instant::now();
        let viewport = size(px(800.), px(600.));
        let motion: Motion = spring::PANEL.into();
        let (state, ..) = placed(None, point(px(0.), px(0.)), viewport, motion, now, false);
        // A group folding above it: 10 px a frame.
        let (state, ..) = placed(Some(state), point(px(0.), px(-10.)), viewport, motion, now, false);
        let next = now + Duration::from_millis(16);
        let (_, offset, moving) = placed(Some(state), point(px(0.), px(-20.)), viewport, motion, next, false);
        assert_eq!((offset, moving), (point(px(0.), px(0.)), false));
    }

    struct Column {
        tall: f32,
    }

    impl Render for Column {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui_kit::component::v_flex()
                .w(px(200.))
                .child(fit("box", div().h(px(self.tall)).w_full()))
                .child(div().h(px(10.)).w_full().debug_selector(|| "below".into()))
        }
    }

    fn below(cx: &mut gpui_kit::VisualTestContext) -> f32 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        f32::from(cx.debug_bounds("below").unwrap().top())
    }

    #[gpui_kit::test]
    fn a_fit_grows_to_its_content_on_the_clock(cx: &mut TestAppContext) {
        let (column, cx) = cx.add_window_view(|_, _| Column { tall: 40. });
        let top = below(cx) - 40.;
        below(cx);
        column.update(cx, |column, cx| {
            column.tall = 100.;
            cx.notify();
        });
        assert_eq!(below(cx) - top, 40., "the frame the content grew: still the old height");
        cx.executor().advance_clock(Duration::from_millis(100));
        let mid = below(cx) - top;
        assert!(mid > 40. && mid < 100., "{mid}");
        cx.executor().advance_clock(Duration::from_secs(1));
        below(cx);
        assert_eq!(below(cx) - top, 100.);
    }
}
