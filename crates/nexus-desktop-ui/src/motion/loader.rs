//! The turning ring a wait shows beside its words: a clone, a setup step, a slash menu read. Lucide's `LoaderCircle`,
//! one turn a second at [`super::LOOP_FPS`].

use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::{
    Animation, AnimationExt as _, ElementId, Hsla, IntoElement, Pixels, Styled as _, Transformation, percentage,
};

/// One turn of the ring.
pub const LOADER_TURN: Duration = Duration::from_millis(1000);

/// The ring, `size` wide, in `color`. `id` names the wait, so its turn keeps going across frames.
pub fn loader(id: impl Into<ElementId>, size: Pixels, color: Hsla) -> impl IntoElement {
    Icon::new(Lucide::LoaderCircle)
        .size(size)
        .text_color(color)
        .with_animation(
            id,
            Animation::new(LOADER_TURN).repeat().with_max_fps(super::LOOP_FPS),
            |icon, delta| icon.transform(Transformation::rotate(percentage(delta))),
        )
}
