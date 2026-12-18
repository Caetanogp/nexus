// GPUI's style transition (`vendor/gpui-pre/src/elements/style_transition.rs`) is tested here: the vendored copy
// omits upstream's test fixtures, so its own tests do not build.
use std::time::{Duration, Instant};

use gpui_kit::{
    Context, Fill, Hsla, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Render, Style,
    StyleTransition, StyleTransitionState, Styled as _, TestAppContext, Window, div, hsla, point, px,
};

use super::HoverFade as _;

const FADE: StyleTransition = StyleTransition::new(0.12, 0.28);

fn styled(background: Option<Hsla>) -> Style {
    Style {
        background: background.map(Fill::from),
        ..Style::default()
    }
}

fn drawn(style: &Style) -> Hsla {
    style
        .background
        .as_ref()
        .and_then(|fill| fill.color())
        .and_then(|background| background.as_solid())
        .unwrap_or_else(Hsla::transparent_black)
}

#[test]
fn a_hover_background_fades_in_and_out_and_then_stops() {
    let grey = hsla(0., 0., 0.5, 1.);
    let start = Instant::now();
    let mut painted = StyleTransitionState::default();
    assert!(
        !FADE.step(false, &mut styled(None), &mut painted, start, false),
        "a first draw sits still"
    );
    let mut hovered = styled(Some(grey));
    assert!(FADE.step(true, &mut hovered, &mut painted, start, false));
    assert_eq!(drawn(&hovered).a, 0., "starts where it was");
    let mut hovered = styled(Some(grey));
    FADE.step(
        true,
        &mut hovered,
        &mut painted,
        start + Duration::from_millis(40),
        false,
    );
    let mid = drawn(&hovered);
    assert!(mid.a > 0.2 && mid.a < 1., "{mid:?}");
    assert!(
        (mid.l - 0.5).abs() < 0.01,
        "the same grey, fading, never darker: {mid:?}"
    );
    let later = start + Duration::from_millis(400);
    let mut hovered = styled(Some(grey));
    assert!(
        !FADE.step(true, &mut hovered, &mut painted, later, false),
        "settled: no more frames"
    );
    assert_eq!(drawn(&hovered), grey);
    // The pointer leaves: it fades out on the slower spring.
    assert!(FADE.step(false, &mut styled(None), &mut painted, later, false));
    let mut left = styled(None);
    FADE.step(false, &mut left, &mut painted, later + Duration::from_millis(40), false);
    assert!(drawn(&left).a > 0.5, "out slower than in: {:?}", drawn(&left));
}

#[test]
fn leaving_half_way_turns_around_from_where_it_is() {
    let grey = hsla(0., 0., 0.5, 1.);
    let start = Instant::now();
    let mut painted = StyleTransitionState::default();
    FADE.step(false, &mut styled(None), &mut painted, start, false);
    FADE.step(true, &mut styled(Some(grey)), &mut painted, start, false);
    let half = start + Duration::from_millis(30);
    let mut hovered = styled(Some(grey));
    FADE.step(true, &mut hovered, &mut painted, half, false);
    let at = drawn(&hovered).a;
    let mut left = styled(None);
    FADE.step(false, &mut left, &mut painted, half, false);
    assert_eq!(drawn(&left).a, at, "no jump back to where it started");
    let mut left = styled(None);
    FADE.step(false, &mut left, &mut painted, half + Duration::from_millis(8), false);
    assert!(drawn(&left).a > 0., "and it keeps some of its way in, then turns");
}

#[test]
fn reduced_motion_switches_at_once() {
    let grey = hsla(0., 0., 0.5, 1.);
    let start = Instant::now();
    let mut painted = StyleTransitionState::default();
    FADE.step(false, &mut styled(None), &mut painted, start, true);
    let mut hovered = styled(Some(grey));
    assert!(!FADE.step(true, &mut hovered, &mut painted, start, true));
    assert_eq!(drawn(&hovered), grey);
}

struct Button;

impl Render for Button {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(200.)).child(
            div()
                .id("button")
                .size(px(100.))
                .hover(|style| style.bg(hsla(0., 0., 0.5, 1.)))
                .hover_fade(),
        )
    }
}

fn asks_for_a_frame(cx: &mut gpui_kit::VisualTestContext) -> bool {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.simulate_next_frame(cx)) > 0
}

#[gpui_kit::test]
fn a_faded_hover_asks_for_frames_only_while_it_fades(cx: &mut TestAppContext) {
    let (_, cx) = cx.add_window_view(|_, _| Button);
    // The pointer starts at the window's corner, over the button.
    cx.simulate_mouse_move(point(px(150.), px(150.)), None, Modifiers::none());
    asks_for_a_frame(cx);
    assert!(!asks_for_a_frame(cx), "nothing moves at rest");
    cx.simulate_mouse_move(point(px(50.), px(50.)), None, Modifiers::none());
    assert!(asks_for_a_frame(cx), "the hover fades in");
    cx.executor().advance_clock(Duration::from_secs(1));
    asks_for_a_frame(cx);
    assert!(!asks_for_a_frame(cx), "settled under the pointer: no more frames");
    cx.simulate_mouse_move(point(px(150.), px(150.)), None, Modifiers::none());
    assert!(asks_for_a_frame(cx), "the hover fades out");
    cx.executor().advance_clock(Duration::from_secs(1));
    asks_for_a_frame(cx);
    assert!(!asks_for_a_frame(cx), "settled: no more frames");
}

#[gpui_kit::test]
fn reduced_motion_hovers_with_no_frames(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (_, cx) = cx.add_window_view(|_, _| Button);
    cx.simulate_mouse_move(point(px(150.), px(150.)), None, Modifiers::none());
    asks_for_a_frame(cx);
    cx.simulate_mouse_move(point(px(50.), px(50.)), None, Modifiers::none());
    assert!(!asks_for_a_frame(cx));
}
