//! The page's moving parts (boards X1 and X2), on `motion`'s timings. Totals and meters tick over `UI_LONG`. Bar
//! segments resize in place, keyed by what they show, so a metric switch moves them instead of redrawing them. A row
//! that leaves fades out, then folds (`crate::leaving`). Less motion swaps values with no movement: `with_tween` and
//! the leaving lists both check it.

use gpui_kit::{
    Animation, AnimationExt as _, Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Styled,
    div, px, relative,
};
use nexus_desktop_ui::motion::{self, Tween, TweenExt as _};

use crate::leaving::{leave_shape, leave_time};

/// A row leaving its list: it fades over `UI_EXIT`, then its `height` folds over `COLLAPSE`.
pub fn leave<E: IntoElement + Styled + 'static>(row: E, id: impl Into<ElementId>, height: f32) -> impl IntoElement {
    row.with_animation(id, Animation::new(leave_time()), move |row, t| {
        let (opacity, share) = leave_shape(t);
        row.opacity(opacity)
            .min_h(px(0.))
            .h(px(height * share))
            .overflow_hidden()
    })
}

/// A number that ticks to `value` over `UI_LONG`, ease out, drawn in `words`.
pub fn tick(id: impl Into<ElementId>, value: f64, words: impl Fn(f64) -> String + 'static) -> impl IntoElement {
    div().with_tween(
        id,
        value as f32,
        Tween::new(motion::UI_LONG, motion::ease_out),
        move |text, value| text.child(words(f64::from(value))),
    )
}

/// A number that may not be known yet (board L1). None draws `waiting`, a placeholder. The first value fades in over
/// `HOVER`, as [`swap`] does; only a later value ticks to its new number over `UI_LONG`, ease out. A tween drawn for
/// the first time sits at its target, so the first value never ticks up from 0.
pub fn tick_once_known(
    id: impl Into<gpui_kit::SharedString>,
    value: Option<f64>,
    waiting: Div,
    words: impl Fn(f64) -> String + 'static,
) -> gpui_kit::AnyElement {
    let id: gpui_kit::SharedString = id.into();
    let Some(value) = value else {
        return waiting.into_any_element();
    };
    let number = tick(ElementId::Name(id.clone()), value, words);
    div()
        .child(number)
        .with_animation(
            ElementId::Name(format!("{id}-in").into()),
            Animation::new(motion::HOVER).with_easing(motion::standard),
            |number, t| number.opacity(t),
        )
        .into_any_element()
}

/// A bar segment or a meter's fill whose width eases to `share` (0 to 1) of its bar over `UI_LONG`.
pub fn share_width(id: impl Into<ElementId>, share: f32, fill: Div) -> impl IntoElement {
    fill.h_full().with_tween(
        id,
        share.clamp(0., 1.),
        Tween::new(motion::UI_LONG, motion::ease_out),
        |fill, share| fill.w(relative(share)),
    )
}

/// One segment of a stacked bar, keyed by what it shows, so a new metric or a new size resizes it in place. Its 2 px
/// gap sits inside its share, so a segment that eases to nothing takes its gap with it.
pub fn segment(key: String, share: f32, color: gpui_kit::Hsla) -> impl IntoElement {
    let selector = key.clone();
    share_width(
        ElementId::Name(key.into()),
        share,
        div()
            .debug_selector(move || selector.clone())
            .flex_none()
            .overflow_hidden()
            .child(div().h_full().mr(px(2.)).bg(color)),
    )
}

/// Draw again once a row that just left has gone.
pub fn after_leave<T: 'static>(cx: &mut gpui_kit::Context<T>) {
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(leave_time()).await;
        this.update(cx, |_, cx| cx.notify()).ok();
    })
    .detach();
}

/// Words that change in place (a state, a total in a new metric): the new words fade in over `HOVER`. `key` names
/// what they say, so each change plays again.
pub fn swap(id: impl Into<gpui_kit::SharedString>, key: &str, words: impl IntoElement + 'static) -> impl IntoElement {
    let id: gpui_kit::SharedString = id.into();
    div().min_w(px(0.)).child(words).with_animation(
        ElementId::Name(format!("{id}-{key}").into()),
        Animation::new(motion::HOVER).with_easing(motion::standard),
        |words, t| words.opacity(t),
    )
}
