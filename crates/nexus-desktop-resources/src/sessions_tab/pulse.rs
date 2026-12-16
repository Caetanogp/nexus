//! A working row's breathing dot (board X1), as a view of its own. Its animation frames notify this view, not the
//! page. GPUI still draws the page again on each frame, because a dirty view marks its ancestors dirty. The page's
//! `render` only reads the cached `Derived` state, so those frames stay cheap.

use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt as _, Context, IntoElement, Render, Window, div, px};
use nexus_desktop_ui::motion;

/// The dot. Less motion holds it still.
pub struct PulseDot;

impl Render for PulseDot {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = nexus_desktop_ui::palette::current(cx);
        div()
            .size(px(7.))
            .flex_none()
            .rounded(px(4.))
            .bg(palette.strong)
            .with_animation(
                "resources-pulse",
                Animation::new(motion::PULSE)
                    .repeat()
                    .with_max_fps(motion::LOOP_FPS)
                    .with_easing(gpui_kit::pulsating_between(0.62, 1.)),
                |dot, delta| dot.opacity(delta),
            )
    }
}
