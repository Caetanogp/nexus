//! Nexus: an element's paint properties follow its style changes smoothly, as a CSS `transition` does for `:hover`.
//!
//! Upstream applies a `.hover()`, `.active()` or focus style in the frame the state changes, so a pointer that runs
//! down a list flashes each row. An element with an id and [`InteractiveElement::style_transition`] keeps the
//! background, border colour, text colour and opacity it drew last, and springs them to what its style resolves to
//! now. Layout properties never move: nothing reflows per frame.
//!
//! Each value keeps its speed when its target changes, so a pointer that leaves half way turns the fade around. Colours
//! move in premultiplied RGBA, so a fade from no background to a colour never passes through grey. A frame is asked
//! for only while something moves, and `App::reduce_motion` switches at once, as upstream does.
//!
//! [`InteractiveElement::style_transition`]: crate::InteractiveElement::style_transition

use std::time::Instant;

use crate::{App, Fill, Hsla, Rgba, SpringConfig, SpringState, Style, Window};

/// How an element's paint properties follow its state: one spring while the element becomes engaged (hovered,
/// pressed or focused), another as it lets go. Each is a response in seconds: the time one swing of the spring would
/// take with no damping. Both are critically damped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StyleTransition {
    /// The response while the element becomes engaged.
    pub enter: f32,
    /// The response while it lets go.
    pub exit: f32,
}

impl StyleTransition {
    /// A transition with these responses, in seconds.
    pub const fn new(enter: f32, exit: f32) -> Self {
        Self { enter, exit }
    }

    fn config(response: f32) -> SpringConfig {
        let frequency = std::f32::consts::TAU / response.max(1e-3);
        SpringConfig::new(frequency * frequency, 2. * frequency, 1.)
    }
}

/// The background, the border colour, the text colour and the opacity.
const GROUPS: usize = 4;
const EPSILON: f32 = 0.002;

/// What an element drew last: per property, where it is, how fast it moves and where it goes. Kept in the element's
/// state; public so tests outside GPUI can step a transition ([`StyleTransition::step`]).
#[derive(Clone, Default)]
pub struct StyleTransitionState {
    groups: [Option<Moving>; GROUPS],
    at: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Moving {
    position: [f32; 4],
    velocity: [f32; 4],
    target: [f32; 4],
    settled: bool,
}

fn premultiplied(color: Hsla) -> [f32; 4] {
    let rgba = Rgba::from(color);
    [rgba.r * rgba.a, rgba.g * rgba.a, rgba.b * rgba.a, rgba.a]
}

fn color(channels: [f32; 4]) -> Hsla {
    let a = channels[3].clamp(0., 1.);
    if a <= f32::EPSILON {
        return Hsla::transparent_black();
    }
    let channel = |value: f32| (value / a).clamp(0., 1.);
    Hsla::from(Rgba {
        r: channel(channels[0]),
        g: channel(channels[1]),
        b: channel(channels[2]),
        a,
    })
}

/// The values `style` resolves to, per group. `None`: a value that cannot move (a gradient, an inherited colour).
fn targets(style: &Style) -> [Option<[f32; 4]>; GROUPS] {
    let background = match &style.background {
        None => Some([0.; 4]),
        Some(fill) => fill
            .color()
            .and_then(|background| background.as_solid())
            .map(premultiplied),
    };
    let border = Some(premultiplied(
        style.border_color.unwrap_or_else(Hsla::transparent_black),
    ));
    let text = style.text.color.map(premultiplied);
    let opacity = Some([style.opacity.unwrap_or(1.), 0., 0., 0.]);
    [background, border, text, opacity]
}

/// Move `moving` on by `dt` seconds toward its target. Returns whether it has arrived.
fn advance(moving: &mut Moving, config: SpringConfig, dt: f32) -> bool {
    let (frequency, _) = config.canonical();
    let mut settled = true;
    for i in 0..4 {
        let state = config.step(
            SpringState {
                position: moving.position[i],
                velocity: moving.velocity[i],
            },
            moving.target[i],
            dt,
        );
        moving.position[i] = state.position;
        moving.velocity[i] = state.velocity;
        settled &= (state.position - moving.target[i]).abs() <= EPSILON && state.velocity.abs() <= EPSILON * frequency;
    }
    if settled {
        moving.position = moving.target;
        moving.velocity = [0.; 4];
    }
    moving.settled = settled;
    settled
}

impl StyleTransition {
    /// Draw `style` as `painted` has it now, moving toward what `style` says, and remember it. `engaged`: the element
    /// is hovered, pressed or focused, so it moves on the `enter` spring. `reduced`: reduced motion, so it switches at
    /// once. Returns whether it still moves. A pure function of its inputs: elements call it as they draw.
    pub fn step(
        &self,
        engaged: bool,
        style: &mut Style,
        painted: &mut StyleTransitionState,
        now: Instant,
        reduced: bool,
    ) -> bool {
        step(self, engaged, style, painted, now, reduced)
    }
}

fn step(
    transition: &StyleTransition,
    engaged: bool,
    style: &mut Style,
    painted: &mut StyleTransitionState,
    now: Instant,
    reduced: bool,
) -> bool {
    let config = StyleTransition::config(if engaged { transition.enter } else { transition.exit });
    let dt = painted
        .at
        .map_or(0., |at| now.saturating_duration_since(at).as_secs_f32());
    painted.at = Some(now);
    let mut moving = false;
    for (slot, target) in painted.groups.iter_mut().zip(targets(style)) {
        *slot = match (*slot, target) {
            (_, None) => None,
            (None, Some(target)) => Some(Moving {
                position: target,
                velocity: [0.; 4],
                target,
                settled: true,
            }),
            (Some(mut current), Some(target)) => {
                if reduced {
                    current.position = target;
                    current.velocity = [0.; 4];
                    current.settled = true;
                } else if !current.settled || current.target != target {
                    advance(&mut current, config, dt);
                    if current.target != target {
                        current.target = target;
                        current.settled = false;
                    }
                }
                current.target = target;
                Some(current)
            }
        };
        moving |= slot.is_some_and(|slot| !slot.settled);
    }
    // Draw the values that still move; a settled one is the style's own value, exactly.
    let [background, border, text, opacity] = painted.groups;
    if let Some(background) = background.filter(|group| !group.settled) {
        style.background = Some(Fill::from(color(background.position)));
    }
    if let Some(border) = border.filter(|group| !group.settled) {
        style.border_color = Some(color(border.position));
    }
    if let Some(text) = text.filter(|group| !group.settled) {
        style.text.color = Some(color(text.position));
    }
    if let Some(opacity) = opacity.filter(|group| !group.settled) {
        style.opacity = Some(opacity.position[0].clamp(0., 1.));
    }
    moving
}

/// [`step`] as an element draws: on the app's clock, asking for a frame while anything moves.
pub(crate) fn apply(
    transition: &StyleTransition,
    engaged: bool,
    style: &mut Style,
    painted: &mut StyleTransitionState,
    window: &mut Window,
    cx: &App,
) {
    let now = cx.background_executor().now();
    if transition.step(engaged, style, painted, now, cx.reduce_motion()) {
        window.request_animation_frame();
    }
}
