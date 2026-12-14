//! The chat's composer draws in place on a frame where it changed and cached on a frame where it did not
//! (`composer_cache.rs`). Both must put its icons on the same device pixels. Otherwise a centered icon, such as the
//! "+" or the mic, moves a pixel back and forth while a chat answers, at a fractional display scale.
use super::{Probe, ask, delta, fixture, named};
use gpui_kit::{TestAppContext, VisualTestContext, px, size};

#[gpui_kit::test]
fn the_composers_icons_keep_their_pixels_between_a_plain_and_a_cached_frame(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let a = ask(&workspace, cx, &probe, "Question");
    named(&probe, &a, "a");
    delta(&probe, &a, "An");
    cx.run_until_parked();
    // The "+" icon's corner, in device pixels.
    let icon = |cx: &mut VisualTestContext, scale: f32| {
        let bounds = cx.debug_bounds("composer-attach-icon").expect("the + icon");
        (
            (f32::from(bounds.origin.x) * scale).round(),
            (f32::from(bounds.origin.y) * scale).round(),
        )
    };
    let mut moved = Vec::new();
    for scale in [1.25, 1.5, 1.75] {
        for width in [1001., 1002., 1003., 1205., 1206., 1407.] {
            cx.simulate_resize(size(px(width), px(803.)));
            cx.simulate_scale_factor_change(scale);
            cx.run_until_parked();
            // A Workspace change draws the composer in place.
            workspace.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            let plain = icon(cx, scale);
            // A token draws it cached.
            delta(&probe, &a, " more");
            cx.run_until_parked();
            let cached = icon(cx, scale);
            if plain != cached {
                moved.push((scale, width, plain, cached));
            }
        }
    }
    assert!(
        moved.is_empty(),
        "the + icon moved between a plain and a cached frame (scale, width, plain, cached): {moved:?}"
    );
}
