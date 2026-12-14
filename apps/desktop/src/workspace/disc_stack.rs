//! A stack of small discs, each laid over the one before it, then "+N": the online teammates on the New session row
//! (`team_presence.rs`) and the senders of a group of agent messages (`session_message/agent_messages.rs`). Under the
//! pointer the discs spread apart, so each one shows whole.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::motion::{self, TweenExt as _};
use crate::palette::Palette;

/// A stacked disc's size.
pub(super) const STACK_DISC: f32 = 18.;
/// How far a stacked disc covers the one before it, at rest.
pub(super) const STACK_OVERLAP: f32 = 5.;
/// The gap between discs while the pointer is over the stack.
pub(super) const STACK_SPREAD: f32 = 4.;

/// A disc's left margin at `value` of the spread: the overlap at 0, the gap at 1.
pub(super) fn stack_step(value: f32) -> f32 {
    -STACK_OVERLAP + (STACK_OVERLAP + STACK_SPREAD) * value
}

/// The soft shadow a stacked disc casts to its left, onto the disc it covers. Two discs can get the same colour, and
/// without it their edge disappears. It is lighter on a light palette, where black reads stronger.
pub(super) fn stack_shadow(palette: Palette) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: black().opacity(if palette.dark { 0.55 } else { 0.2 }),
        offset: point(px(-1.), px(0.)),
        blur_radius: px(3.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// The stack spreads with the UI's open duration and closes quicker, as a menu does.
pub(super) fn stack_tween(spread: bool) -> motion::Tween {
    motion::Tween::new(if spread { motion::UI } else { motion::UI_EXIT }, motion::ease_out)
}

/// The discs (already cut to the ones shown) laid over each other, then "+`more`". `id` keeps each disc's spread
/// across frames; `spread`: the pointer is over the stack.
pub(super) fn disc_stack(id: &str, discs: Vec<Stateful<Div>>, more: usize, spread: bool, palette: Palette) -> Div {
    let tween = stack_tween(spread);
    h_flex()
        .flex_none()
        .children(discs.into_iter().enumerate().map(|(index, disc)| {
            if index == 0 {
                return disc.into_any_element();
            }
            disc.shadow(stack_shadow(palette))
                .with_tween(
                    SharedString::from(format!("{id}-step-{index}")),
                    if spread { 1. } else { 0. },
                    tween,
                    |disc, value| disc.ml(px(stack_step(value))),
                )
                .into_any_element()
        }))
        .when(more > 0, |stack| {
            stack.child(
                div()
                    .ml(px(4.))
                    .text_size(px(11.))
                    .text_color(palette.faint)
                    .child(format!("+{more}")),
            )
        })
}
