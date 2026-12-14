//! Bottom-aligned text that grows by a line (live captions): drawn where it was, then eased up into its new place, so
//! the older lines glide up instead of jumping. The growth is read from the content's own layout as it is placed, so
//! the first frame of a new line already starts from the old place. Less motion places it at once.

use std::time::Instant;

use gpui_kit::*;

use super::tween::{Course, Tween};
use super::{UI_LONG, ease_out};

const TWEEN: Tween = Tween::new(UI_LONG, ease_out);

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
    offset: Course,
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
        let now = Instant::now();
        let reduce = cx.reduce_motion();
        let height = bounds.size.height;
        let (offset, moving) = window.with_element_state(id.unwrap(), |kept: Option<Kept>, _| {
            let mut kept = kept.unwrap_or(Kept {
                height,
                offset: Course::new(0., now),
            });
            let (left, _) = kept.offset.at(now, &TWEEN);
            let start = grown_offset(kept.height, height, left);
            if reduce {
                kept.offset = Course::new(0., now);
            } else if start != left {
                kept.offset = Course::new(start, now);
                kept.offset.retarget(0., now, &TWEEN);
            }
            kept.height = height;
            (kept.offset.at(now, &TWEEN), kept)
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
