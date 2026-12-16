//! New session's small drawing pieces: the where line's chips, the composer toolbar's chip, the usage donut, the
//! one-row note under the where line, and the Cloud row's closed note.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::effort::EFFORTS;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::motion::{self, TweenExt as _};
use nexus_desktop_ui::palette::Palette;
use nexus_workbench::event::Effort;

/// A chip of the where line: an icon, a value and, when it opens a menu, a chevron. The label truncates, its tooltip has it whole.
pub fn context_chip(
    id: &'static str,
    icon: Lucide,
    label: SharedString,
    open: Option<bool>,
    frosted: bool,
    palette: Palette,
) -> Stateful<Div> {
    where_chip(id, icon, label, open, frosted, false, palette)
}

/// A where-line chip that, `icon_only`, keeps just its icon in a 28px square: a narrow strip's section and machine
/// (`composer_strip::StripTier`). Its tooltip still names it.
pub fn where_chip(
    id: &'static str,
    icon: Lucide,
    label: SharedString,
    open: Option<bool>,
    frosted: bool,
    icon_only: bool,
    palette: Palette,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .relative()
        .when(frosted, |chip| {
            chip.child(nexus_desktop_ui::art_glass::frost(
                6.,
                palette.solid().raised.opacity(0.6),
                Some(palette.solid().border),
            ))
        })
        .map(|chip| {
            if icon_only {
                chip.flex_none().w(px(28.)).justify_center()
            } else {
                chip.flex_shrink(1.).min_w_0().max_w(px(240.)).px(px(8.))
            }
        })
        .h(px(28.))
        .gap(px(6.))
        .rounded(px(6.))
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(palette.muted)
        .when(open == Some(true), |chip| chip.bg(palette.hover))
        .child(glyph(icon, palette.muted).size(px(14.)))
        .role(if open.is_some() || id == "launch-repo" {
            Role::Button
        } else {
            Role::Label
        })
        .aria_label(label.clone())
        .tooltip({
            let label = label.clone();
            move |window, cx| Tooltip::new(label.clone()).build(window, cx)
        })
        .when(!icon_only, |chip| chip.child(div().min_w_0().truncate().child(label)))
        .when(open.is_some(), |chip| {
            chip.cursor_pointer().hover(|style| style.bg(palette.hover))
        })
        .when_some(open.filter(|_| !icon_only), |chip, open| {
            chip.child(
                // The chevron turns over while the menu is open, as the chat composer's model chip's.
                Icon::new(Lucide::ChevronDown)
                    .size(px(14.))
                    .text_color(palette.faint)
                    .with_tween(
                        SharedString::from(format!("{id}-chevron")),
                        if open { 1. } else { 0. },
                        motion::Tween::new(motion::COLLAPSE, motion::ease_out),
                        |icon, turn| icon.rotate(radians(std::f32::consts::PI * turn)),
                    ),
            )
        })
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

/// A one-row note under the where line (a link that found no project, or the Nexus app owning Code sessions), its
/// text on the chips' icon column, with an optional action at the right.
pub fn home_note(note: SharedString, action: Option<AnyElement>, palette: Palette) -> impl IntoElement {
    h_flex()
        .mt(px(16.))
        .h(px(28.))
        .pl(px(12.))
        .pr(px(4.))
        .gap(px(8.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(palette.muted)
                .child(note),
        )
        .children(action)
}

/// A chip in the composer's toolbar: 28 tall, the 14 icon and 13 text, `menu-hover` while hovered or open. `icon_only`
/// makes it a 28 square (narrow panes, or a chip with no words).
pub fn toolbar_chip(id: &'static str, open: bool, icon_only: bool, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .role(Role::Button)
        .flex_none()
        .h(px(28.))
        .gap(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(palette.foreground)
        .map(|chip| {
            if icon_only {
                chip.w(px(28.)).justify_center()
            } else {
                chip.px(px(8.))
            }
        })
        .hover(|style| style.bg(palette.menu_hover))
        .when(open, |chip| chip.bg(palette.menu_hover))
}

/// An effort's word in the chip and the picker ("XHigh" reads "Extra high", no thinking reads "Off").
pub fn effort_name(effort: Effort) -> &'static str {
    match effort {
        Effort::Disabled => "Off",
        Effort::Xhigh => "Extra high",
        _ => EFFORTS
            .iter()
            .find(|(level, _)| *level == effort)
            .map_or("Default", |(_, name)| *name),
    }
}

/// The Cloud row's hint in "Runs on".
pub const CLOUD_HINT: &str = "A machine of its own. Keeps running when you close the laptop";

/// Why Cloud is greyed in "Runs on": the line Settings › Cloud shows (`words::unavailable_line`) when the cloud account
/// says cloud machines are unavailable. None while the account is not read or its read failed: Cloud stays enabled, and
/// picking it shows the setup card with its fix (Try again, Sign in).
pub fn cloud_closed(
    account: Option<&Result<nexus_desktop_sessions::cloud::CloudAccount, SharedString>>,
) -> Option<&'static str> {
    match account? {
        Ok(account) if !account.availability.available => Some(nexus_desktop_sessions::cloud::words::unavailable_line(
            account.availability.reason.as_deref(),
        )),
        _ => None,
    }
}

/// The quiet line under the greyed Cloud row: an info icon and muted text, as the project's cloud default row has it.
pub fn cloud_closed_note(reason: &'static str, palette: Palette) -> impl IntoElement {
    h_flex()
        .debug_selector(|| "launch-machine-cloud-reason".into())
        .items_start()
        .gap(px(8.))
        .px(px(10.))
        .pt(px(4.))
        .pb(px(6.))
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(palette.muted)
        .child(
            div()
                .flex_none()
                .pt(px(1.5))
                .child(Icon::new(Lucide::Info).size(px(14.)).text_color(palette.icon)),
        )
        .child(div().flex_1().min_w(px(0.)).child(reason))
}

#[cfg(test)]
mod donut_tests {
    use super::{Palette, usage_donut};
    // `gpui_kit::*` brings a `test` attribute of its own: the standard one is named, so `#[gpui_kit::test]` expands.
    use core::prelude::v1::test;
    use gpui_kit::prelude::*;
    use gpui_kit::*;

    /// A toolbar row too narrow for its children: the donut, then a wide neighbour.
    struct Crowded;

    impl Render for Crowded {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let palette = Palette::for_choice(nexus_desktop_ui::palette::ThemeChoice::Dark, WindowAppearance::Dark);
            div()
                .flex()
                .w(px(40.))
                .child(usage_donut(Some(93), false, palette))
                .child(div().debug_selector(|| "after-donut".into()).w(px(200.)).h(px(10.)))
        }
    }

    #[gpui_kit::test]
    fn donut_keeps_its_width_in_a_crowded_row(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Crowded);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let after = cx.debug_bounds("after-donut").expect("the neighbour is drawn");
        assert_eq!(after.left(), px(14.), "the donut shrank below 14px");
    }
}
