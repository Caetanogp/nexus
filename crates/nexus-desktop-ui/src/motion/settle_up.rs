//! Bottom-aligned text that grows by a line (live captions): drawn where it was, then eased up into its new place, so
//! the older lines glide up instead of jumping. The growth is read from the content's own layout as it is placed, so
//! the first frame of a new line already starts from the old place. Less motion places it at once.

use gpui_kit::*;

use super::UI_LONG;
use super::value::{MotionState, Spring};

/// `content`, easing up by what it grew at its bottom since the last frame. `id` keeps its height and course.
pub fn settle_up(id: impl Into<ElementId>, content: AnyElement) -> SettleUp {
    SettleUp {
        id: id.into(),
        content: Some(content),
    }
}

pub struct SettleUp {
    id: ElementId,
    content: Option<AnyElement>,
}

/// The last height drawn, and the offset's course toward 0.
#[derive(Clone, Copy)]
struct Kept {
    height: Pixels,
    offset: MotionState<f32>,
}

/// The offset at which content that grew from `before` to `after` starts, given the offset `now` still left.
pub fn grown_offset(before: Pixels, after: Pixels, now: f32) -> f32 {
    if before <= px(0.) || after <= before {
        return now;
    }
    now + f32::from(after - before)
}

impl IntoElement for SettleUp {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for SettleUp {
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
        let mut content = self.content.take().expect("laid out once");
        (content.request_layout(window, cx), content)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        content: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = cx.background_executor().now();
        let reduce = cx.reduce_motion();
        let height = bounds.size.height;
        let (offset, moving) = window.with_element_state(id.unwrap(), |kept: Option<Kept>, _| {
            let mut kept = kept.unwrap_or(Kept {
                height,
                offset: MotionState::new(0., now),
            });
            kept.offset.set(0., Spring::lasting(UI_LONG), now);
            // A new line: drawn where it was, and gliding up from there, at the speed the last one still had.
            let grew = grown_offset(kept.height, height, 0.);
            if grew != 0. && !reduce {
                kept.offset.shift(grew, now);
            }
            kept.height = height;
            (kept.offset.sample_or_jump(now, reduce), kept)
        });
        if moving {
            window.request_animation_frame();
        }
        window.with_element_offset(point(px(0.), px(offset)), |window| content.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        content: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        content.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::grown_offset;
    use gpui_kit::px;

    #[test]
    fn a_new_line_starts_where_the_old_ones_were_and_a_first_draw_does_not_move() {
        assert_eq!(grown_offset(px(46.), px(69.), 0.), 23.);
        // A line while the last one still glides: both add up.
        assert_eq!(grown_offset(px(69.), px(92.), 10.), 33.);
        assert_eq!(grown_offset(px(0.), px(92.), 0.), 0., "nothing before: no motion");
        assert_eq!(
            grown_offset(px(92.), px(23.), 5.),
            5.,
            "a new answer does not jump down"
        );
    }
}
