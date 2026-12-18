//! The app's motion: one engine for everything that moves in response to the person or to new data, and the tokens it
//! moves by. Only what arrives now moves; what loads with a view does not.
//!
//! # The engine
//!
//! Every moving value is a [`MotionState`]: where it is, how fast it moves and where it goes. It moves on a
//! [`Spring`] (the default) or an eased curve ([`Motion::ease`]). A spring keeps its speed when its target changes, so
//! a change of mind half way turns around smoothly instead of starting over. Frames are asked for only while a value
//! moves, and reduced motion puts every value at its target at once.
//!
//! The primitives, each keyed by a stable id and kept across frames:
//!
//! - [`AnimateExt::animate`]: any property (opacity, offset, size, colour) of any element.
//!   `el.animate("id", target, spring::UI, |el, v| el.opacity(v))`, with `.from(..)` for an entrance and
//!   `.delay(stagger(i))` for a list.
//! - [`HoverFade::hover_fade`]: an interactive element's `.hover()`, `.active()` and focus styles fade instead of
//!   switching. One call on the element that declares them.
//! - [`hover_fill`]: a fill under a row that fades with the pointer.
//! - [`presence`] / [`presence_of`]: a thing that enters and leaves (a menu, a popover, a cue).
//! - [`glide`]: layout animation. A box whose place changed since the last frame glides there from where it was.
//! - [`fit`]: a box whose content changed height springs to the new height.
//! - [`reveal`] / [`reveal_width`]: an area that opens and closes in the layout.
//!
//! # Tokens
//!
//! The springs are in [`spring`]; the fixed durations (for the few things on a clock: tooltips, a hold-off, loops)
//! are the constants below. A design names one of them for each movement.

mod animate;
mod dot_strip;
mod field;
mod glide;
mod hover;
#[cfg(test)]
mod loops_capped;
mod mark;
mod presence;
mod reveal;
mod settle_up;
mod shimmer;
mod solid;
mod spin;
mod tween;
mod typing;
mod unfurl;
mod value;
mod width;

use std::time::Duration;

pub use animate::{AnimateExt, Animated};
pub use dot_strip::dot_strip;
pub use field::field;
pub use glide::{Fit, Glide, fit, glide};
pub use hover::{HoverFade, hover_fill};
pub use mark::{avatar, breathing_mark};
pub use presence::{Phase, presence, presence_for, presence_of, presence_of_for};
pub use reveal::reveal;
pub use settle_up::settle_up;
pub use shimmer::shimmer;
pub use solid::{Solid, solid};
pub use spin::{Arrival, SpinningMark};
pub use tween::{Tween, TweenExt};
pub use typing::TypingDots;
pub use value::{Animatable, Motion, MotionState, Spring};
pub use width::{collapse_width, reveal_width};

use gpui_kit::base::input::CursorBlink;
use gpui_kit::component::Theme;
use gpui_kit::{
    Animation, AnimationExt as _, App, ElementId, IntoElement, ParentElement as _, SharedString, Styled, Window, px,
};

/// The springs things move on. Critically damped unless named otherwise: they arrive as fast as they can and never
/// pass their target. Each says when it is about 90% of the way.
pub mod spring {
    use super::Spring;

    /// Hover and press feedback arriving (~75 ms): the control answers at once.
    pub const HOVER_IN: Spring = Spring::new(0.12);
    /// Hover feedback leaving (~175 ms): a sweep down a list leaves a short trail, not a row of flashes.
    pub const HOVER_OUT: Spring = Spring::new(0.28);
    /// Menus, popovers, rows, a colour following a state (~160 ms, as `UI`).
    pub const UI: Spring = Spring::new(0.26);
    /// Something that closes or leaves (~70 ms, gone in ~115 ms as `MENU_OUT`): out of the way sooner than it came.
    pub const EXIT: Spring = Spring::new(0.11);
    /// Panels, the sidebar, a box gliding to a new place or size (~260 ms, as `PANEL`).
    pub const PANEL: Spring = Spring::new(0.42);
    /// Something arriving with a little life: a message, a toast. Overshoots by about 4%, then settles.
    pub const POP: Spring = Spring::new(0.38).damping(0.72);
}

impl Spring {
    /// A critically damped spring that has all but arrived (99%) after `duration`, and is 90% of the way at about
    /// 0.6 × `duration`: a fixed ease-out timing turned into a spring, so it can be interrupted, and so what waits for
    /// the old timing (a closed menu that still takes clicks, a test clock) waits no longer.
    pub fn lasting(duration: Duration) -> Self {
        Spring::new((duration.as_secs_f32() / 1.1).max(0.016))
    }
}

/// The delay before the `index`-th item of a list arrives, so a list that comes in at once ripples down: 30 ms a
/// row, and never more than 150 ms, so a long list does not keep the person waiting.
pub fn stagger(index: usize) -> Duration {
    Duration::from_millis((index as u64 * 30).min(150))
}

/// Popover and menu open (`--nx-dur-ui`).
pub const UI: Duration = Duration::from_millis(160);
/// Anything that closes or leaves (`--nx-dur-ui-exit`).
pub const UI_EXIT: Duration = Duration::from_millis(120);
/// Toast, row insert, a message landing (`--nx-dur-ui-long`).
pub const UI_LONG: Duration = Duration::from_millis(200);
/// Sidebar collapse (`--nx-dur-panel`).
pub const PANEL: Duration = Duration::from_millis(280);
/// A menu or popover opening (`UI`), and closing: quicker, as a menu that is done with gets out of the way (Zeron's
/// `MENU_IN` and `MENU_OUT`).
pub const MENU_IN: Duration = UI;
pub const MENU_OUT: Duration = Duration::from_millis(100);
/// A fill or a color following the pointer (Zeron's `HOVER_FADE`, Tailwind's 150ms `transition-colors`).
pub const HOVER: Duration = Duration::from_millis(150);
/// A group folding or unfolding, a chevron turning (Zeron's `COLLAPSE`).
pub const COLLAPSE: Duration = Duration::from_millis(180);
/// The working dot's breath (`--nx-dur-route-pulse`).
pub const PULSE: Duration = Duration::from_millis(2400);
/// The brand's calm working mark (`motion.breathe` in brand v5's `tokens.json`): opacity 1 to .62 and back, in-out.
pub const BREATHE: Duration = Duration::from_millis(3200);

/// How long the pointer rests on a control before its tooltip shows: about a second, so a pass over the window shows
/// none (`tooltip.rs`).
pub const TOOLTIP_DELAY: Duration = Duration::from_millis(1000);
/// While a tooltip shows, and this long after it hides, the next control's tooltip shows at once, as a native toolbar
/// hands off from one button to the next (`tooltip.rs`).
pub const TOOLTIP_HANDOFF: Duration = Duration::from_millis(500);

/// How long a loop for a short wait holds off before it starts (a stopping command's shimmer): a wait that ends
/// sooner shows no loop, so it never flickers.
pub const HOLD_OFF: Duration = Duration::from_millis(400);

/// The frame rate for a loop that never ends (a spinner, a breathing dot, a loading pulse): 30 a second, as the
/// shimmer, the thinking dot and the working dot already run, and as Zeron's shared pulse clock ticks (33ms). An
/// uncapped loop asks for a frame at the display's rate, 60 to 120 a second, and each frame draws again the whole view
/// it sits in: for the working spinner, the stop button and the activity dot that is the whole main area, transcript
/// included, for as long as an agent works.
pub const LOOP_FPS: f32 = 30.;

/// The focused caret becomes steady after a short pause in typing or movement. An unfocused window draws no caret
/// and does not need a blink timer either. The policy is app-wide (GPUI Kit's theme).
pub fn caret_follows_focus(window: &Window, cx: &mut App) {
    let this = window.window_handle().window_id();
    let any_active = window.is_window_active() || cx.active_window().is_some_and(|w| w.window_id() != this);
    let blink = if any_active {
        CursorBlink::default().with_idle_timeout(Duration::from_secs(2))
    } else {
        CursorBlink::steady()
    };
    if Theme::global(cx).cursor_blink != blink {
        Theme::update(cx, |theme| theme.cursor_blink = blink);
    }
}

/// `--nx-ease-out`, `cubic-bezier(0.16, 1, 0.3, 1)`: anything that opens, arrives or moves in.
pub fn ease_out(t: f32) -> f32 {
    cubic_bezier(0.16, 1.0, 0.3, 1.0, t)
}

/// `cubic-bezier(0.4, 0, 0.2, 1)`, Tailwind's and Zeron's standard curve: a color following the pointer.
pub fn standard(t: f32) -> f32 {
    cubic_bezier(0.4, 0.0, 0.2, 1.0, t)
}

/// A CSS `cubic-bezier(x1, y1, x2, y2)` at time `t`: solve the curve's x for `t` (Newton, then bisection), and read its
/// y there.
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let curve = |a: f32, b: f32, s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
    };
    let slope = |a: f32, b: f32, s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * a + 6.0 * u * s * (b - a) + 3.0 * s * s * (1.0 - b)
    };
    let mut s = t;
    for _ in 0..8 {
        let error = curve(x1, x2, s) - t;
        let d = slope(x1, x2, s);
        if error.abs() < 1e-5 {
            return curve(y1, y2, s);
        }
        if d.abs() < 1e-6 {
            break;
        }
        s = (s - error / d).clamp(0.0, 1.0);
    }
    let (mut low, mut high) = (0.0, 1.0);
    s = t;
    for _ in 0..24 {
        let x = curve(x1, x2, s);
        if (x - t).abs() < 1e-5 {
            break;
        }
        if x < t {
            low = s;
        } else {
            high = s;
        }
        s = (low + high) / 2.0;
    }
    curve(y1, y2, s)
}

/// `chat-land` (a question just sent) and `chat-rise` (an answer starting): fade in while moving up `distance` pixels.
pub fn arrive<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    distance: f32,
) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(UI_LONG).with_easing(ease_out),
        move |element, delta| element.opacity(delta).relative().top(px(distance * (1.0 - delta))),
    )
}

/// Debug builds only: `NEXUS_MOTION_SLOW=10` plays every spring, eased value and hover fade ten times slower, so a
/// screen recording shows each step of a movement, as a browser's animation slowdown does. Release builds play at 1.
pub(crate) fn slow_motion() -> f32 {
    #[cfg(debug_assertions)]
    {
        static SLOW: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        *SLOW.get_or_init(|| {
            std::env::var("NEXUS_MOTION_SLOW")
                .ok()
                .and_then(|slow| slow.parse::<f32>().ok())
                .filter(|slow| *slow >= 1.)
                .unwrap_or(1.)
        })
    }
    #[cfg(not(debug_assertions))]
    {
        1.
    }
}

/// A section reveal (`motion.slow` in brand v5's `tokens.json`).
pub const SLOW: Duration = Duration::from_millis(600);

/// One part of a screen that arrives in steps (the sign-in): it rises 8 px and fades in over `SLOW` on the standard
/// curve, `delay` after the screen appeared. Less motion shows it in place (GPUI's one-shot animations end at once).
pub fn rise<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    delay: Duration,
) -> impl IntoElement {
    let length = delay + SLOW;
    element.with_animation(id, Animation::new(length), move |element, delta| {
        let into = length.as_secs_f32() * delta - delay.as_secs_f32();
        let t = cubic_bezier(0.2, 0.7, 0.2, 1., (into / SLOW.as_secs_f32()).clamp(0., 1.));
        element.opacity(t).relative().top(px(8. * (1. - t)))
    })
}

/// A title that changed on screen (its agent named it, or the person renamed it): the new title rises 4 px into place
/// as it fades in (`chat-rise`). `since` is when it changed; a title that loads with its view, or changed while out
/// of sight, does not move. Each title has its own animation, so the next change plays again.
pub fn retitle<E: IntoElement + Styled + 'static>(
    element: E,
    title: &str,
    since: Option<std::time::Instant>,
) -> gpui_kit::AnyElement {
    use std::hash::{Hash, Hasher};
    if !since.is_some_and(|at| at.elapsed() < RETITLE_WINDOW) {
        return element.into_any_element();
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    title.hash(&mut hasher);
    arrive(element, ElementId::NamedInteger("retitle".into(), hasher.finish()), 4.).into_any_element()
}

/// How long after a title changes its motion may start: a frame that draws it late still plays the whole motion.
const RETITLE_WINDOW: Duration = Duration::from_millis(600);

/// The size an agent's live mark takes beside a line of text (`solid`, `breathing_mark`): a little over the line's
/// 14 px text, so the 3D icon's depth and the breathing layers read.
pub const LIVE_MARK: f32 = 18.;

/// What an answer shows before its first word: one of the 3D icons (`solid`, picked from `turn`) beside a plain
/// "Thinking…", the row's one moving thing. `id` names the row; `turn` names the answer, so its icon holds.
pub fn thinking(id: impl Into<SharedString>, turn: u64, palette: crate::palette::Palette) -> impl IntoElement {
    let id: SharedString = id.into();
    gpui_kit::component::h_flex()
        .gap(px(8.))
        .child(solid(id, Solid::pick(turn), LIVE_MARK, palette.foreground))
        .child(gpui_kit::div().text_color(palette.muted).child("Thinking…"))
}

/// A received message popping in, as in Messages: it fades in and rises 6 px with a small overshoot, then settles.
/// GPUI draws no scale on a box, so the overshoot stands in for the bubble's grow. Under less motion it shows in place.
pub fn pop<E: IntoElement + Styled + 'static>(element: E, id: impl Into<ElementId>) -> impl IntoElement {
    element.with_animation(id, Animation::new(POP).with_easing(back_out), |element, t| {
        element.opacity(t.clamp(0., 1.)).relative().top(px(6. * (1. - t)))
    })
}

/// A message popping in (`pop`).
pub const POP: Duration = Duration::from_millis(260);

/// `cubic-bezier(0.34, 1.56, 0.64, 1)`, a back-out curve: past the end by about 10%, then back.
pub fn back_out(t: f32) -> f32 {
    cubic_bezier(0.34, 1.56, 0.64, 1., t)
}

/// Fade out only: what a cross-fade leaves (the receipt that was).
pub fn fade_out<E: IntoElement + Styled + 'static>(element: E, id: impl Into<ElementId>) -> impl IntoElement {
    element.with_animation(id, Animation::new(UI).with_easing(ease_out), |element, delta| {
        element.opacity(1. - delta)
    })
}

/// `chat-fade`: fade in only (a popover, the jump-to-latest button).
pub fn fade_in<E: IntoElement + Styled + 'static>(element: E, id: impl Into<ElementId>) -> impl IntoElement {
    element.with_animation(id, Animation::new(UI).with_easing(ease_out), |element, delta| {
        element.opacity(delta)
    })
}

/// A dragged size coming to rest on its last whole step (a shell's well on its last line): as quick as an exit.
pub const SETTLE: Duration = UI_EXIT;
/// How long a scrollbar stays after the last wheel turn, before it fades out.
pub const SCROLLBAR_LINGER: Duration = Duration::from_millis(800);
/// How far a shell joining a split slides in from the right.
const SLIDE_IN: f32 = 16.;

/// A control that shows only when it is wanted (a resize grip, a scrollbar): its opacity eases to `opacity` over
/// `HOVER`, on the standard curve, and turns around from where it is.
pub fn fade_to<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    opacity: f32,
) -> impl IntoElement {
    element.with_tween(id, opacity, Tween::new(HOVER, standard), |element, value| {
        element.opacity(value)
    })
}

/// A box whose height changes: it eases to `height` over `duration`, ease out, from where it is drawn now. Use `PANEL`
/// for a box that takes the pane or gives it back (a maximized well), `SETTLE` for a drag's last step, and
/// `Duration::ZERO` while a drag moves it, so it follows the pointer. Keep the same `id` for all three: the element
/// must stay in the tree while it drags, or the element under it loses its press. A box that loads with its view sits
/// still.
pub fn ease_height<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    height: f32,
    duration: Duration,
) -> impl IntoElement {
    element.with_tween(id, height, Tween::new(duration, ease_out), |element, value| {
        element.h(px(value))
    })
}

/// A shell joining a split: it slides in `SLIDE_IN` px from the right and fades in over `PANEL`, ease out.
pub fn slide_in<E: IntoElement + Styled + 'static>(element: E, id: impl Into<ElementId>) -> impl IntoElement {
    element.with_animation(id, Animation::new(PANEL).with_easing(ease_out), |element, delta| {
        element.opacity(delta).relative().left(px(SLIDE_IN * (1. - delta)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spring_lasting_a_duration_has_arrived_by_then_and_not_long_before() {
        let start = std::time::Instant::now();
        let mut value = MotionState::new(0f32, start);
        value.set(1., Spring::lasting(UI), start);
        let half = value.sample(start + UI / 2).0;
        assert!(half > 0.5 && half < 0.9, "{half}");
        let end = value.sample(start + UI).0;
        assert!(end > 0.99, "{end}");
    }

    #[gpui_kit::test]
    fn an_active_window_sets_a_finite_caret_blink_timeout(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::VisualContext as _;

        cx.update(gpui_kit::init);
        let cx = cx.add_empty_window();
        let handle = cx.window_handle();
        handle.update(cx, |_, window, _| window.activate_window()).unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |_, window, cx| {
                assert!(window.is_window_active());
                caret_follows_focus(window, cx);
                let blink = Theme::global(cx).cursor_blink;
                assert_eq!(blink.interval(), CursorBlink::default().interval());
                assert_eq!(blink.idle_timeout(), Some(Duration::from_secs(2)));
            })
            .unwrap();
    }

    #[test]
    fn the_curve_starts_and_ends_in_place() {
        assert!(ease_out(0.0).abs() < 1e-3);
        assert!((ease_out(1.0) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn ease_out_moves_most_of_the_way_early() {
        // cubic-bezier(0.16, 1, 0.3, 1) is about 83% of the way at a quarter of the time.
        assert!((ease_out(0.25) - 0.826).abs() < 0.01);
        assert!(ease_out(0.5) > ease_out(0.25));
    }

    #[test]
    fn linear_is_identity() {
        for t in [0.1, 0.4, 0.7] {
            assert!((cubic_bezier(1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, t) - t).abs() < 1e-3);
        }
    }
}
