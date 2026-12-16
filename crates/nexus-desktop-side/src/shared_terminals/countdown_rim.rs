//! The countdown of a finished command, drawn as the top rim of its row or card. The rim is a box at the row's size
//! and corner radius with only a top border, so it thins along each corner and ends where the curve meets the side.
//! The time left clips it from the right. GPUI clips to rectangles, so the rim keeps the row's full width inside a clip
//! as wide as the time left. The track draws the whole rim, which shows the row's corners even with no fill under it.
use super::*;

/// The rim's thickness at the straight part of the edge.
const WIDTH: f32 = 2.;

/// The clip's share of the row, and the rim's width as a share of the clip, so the rim inside stays as wide as the row.
/// None when no time is left.
fn fill_span(left: f32) -> Option<(f32, f32)> {
    let left = left.clamp(0., 1.);
    (left > 0.001).then(|| (left, 1. / left))
}

/// One rim. It is twice the row's height and the row clips it, so its bottom corners, where GPUI's quad shader leaves a
/// faint trace of the border color, lie outside the row.
fn edge(radius: f32, color: Hsla) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(relative(2.))
        .rounded(px(radius))
        .border_t(px(WIDTH))
        .border_color(color)
}

/// The rim over a row or card with corner `radius`. `left` is the share of the time still left, from 1 down to 0. Lay it
/// over the row, after it, inside a parent that is `relative()`.
pub(super) fn rim(radius: f32, left: f32, failed: bool, palette: Palette) -> Div {
    let fill = if failed { palette.destructive } else { palette.muted };
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .overflow_hidden()
        .child(edge(radius, palette.hover))
        .children(fill_span(left).map(|(clip, inner)| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .w(relative(clip))
                .overflow_hidden()
                .child(edge(radius, fill).w(relative(inner)))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_fill_keeps_the_rows_width_inside_a_clip_as_wide_as_the_time_left() {
        assert_eq!(fill_span(1.), Some((1., 1.)));
        let (clip, inner) = fill_span(0.25).unwrap();
        assert_eq!(clip, 0.25);
        assert!((clip * inner - 1.).abs() < 1e-6, "the rim inside spans the whole row");
        assert_eq!(fill_span(1.5), Some((1., 1.)), "more than all the time is all of it");
    }

    #[test]
    fn no_time_left_draws_no_fill() {
        assert_eq!(fill_span(0.), None);
        assert_eq!(fill_span(-0.2), None);
    }
}
