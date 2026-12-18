//! The usage gauge: a session composer's (`nexus-desktop-new-session`'s chips) and a bot chat's who-pays strip.

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::palette::Palette;
use crate::tooltip::Tip as _;

/// The gauge's chip in a composer's strip: quiet until hovered, its hover `hint` naming who pays and what is left. While
/// its popover is `open` the chip holds the hover's look and the hover rests, as the popover says the same. The caller
/// adds the mark, the number and what a click opens.
pub fn usage_gauge(id: impl Into<ElementId>, hint: SharedString, open: bool, palette: Palette) -> Stateful<Div> {
    gpui_kit::component::h_flex()
        .id(id)
        .role(Role::Button)
        .aria_label(hint.clone())
        .flex_none()
        .h(px(26.))
        .px(px(4.))
        .gap(px(5.))
        .rounded(px(6.))
        .text_size(px(13.))
        .text_color(palette.faint)
        .cursor_pointer()
        .hover(|style| style.text_color(palette.foreground))
        .when(open, |gauge| {
            gauge.bg(palette.menu_hover).text_color(palette.foreground)
        })
        .when(!open, |gauge| gauge.tip_status(hint))
}

/// The donut: the share used as an arc over a full track, 2px thick. Low, the arc is the billing amber. Hollow (no
/// arc) when nothing was read or nothing is used. The Overview's Context fact uses it as its gauge.
pub fn usage_donut(used: Option<i64>, low: bool, palette: Palette) -> impl IntoElement {
    let arc = if low { palette.warning } else { palette.muted };
    gpui_kit::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let radius = 5.5_f32;
            for (fraction, color) in [(1., palette.border), (used.unwrap_or(0) as f32 / 100., arc)] {
                if fraction <= 0. {
                    continue;
                }
                let mut path = gpui_kit::PathBuilder::stroke(px(2.));
                for step in 0..=100 {
                    let angle = -std::f32::consts::FRAC_PI_2 + fraction * std::f32::consts::TAU * step as f32 / 100.;
                    let point =
                        gpui_kit::point(center.x + px(radius * angle.cos()), center.y + px(radius * angle.sin()));
                    if step == 0 {
                        path.move_to(point);
                    } else {
                        path.line_to(point);
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .size(px(14.))
    // A crowded toolbar row would shrink its width and clip the ring's sides.
    .flex_none()
}
