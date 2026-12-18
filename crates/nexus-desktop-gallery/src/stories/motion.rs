//! The motion helpers (`motion.rs`, `motion/`). Replay starts a one-shot motion again, and flips a toggle (a
//! presence, a reveal, a tween) to its other side. Shots draw the frame after every one-shot motion has ended.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::menu::{menu_box, menu_row};
use nexus_desktop_ui::motion::{self, TweenExt as _};
use nexus_desktop_ui::palette::Palette;

use crate::sheet::{Sheet, cell};
use crate::stage::Stage;

/// A small card to move.
fn chip(text: &str, p: Palette) -> Div {
    div()
        .px(px(12.))
        .py(px(8.))
        .rounded(px(nexus_desktop_ui::tokens::radius::CONTROL))
        .bg(p.bubble)
        .text_color(p.foreground)
        .child(text.to_string())
}

/// Open on the first frame, then the other side on each Replay.
fn shown(s: &Sheet) -> bool {
    s.replay().is_multiple_of(2)
}

pub fn arrive(s: &mut Sheet, _: &mut Window, _: &mut Context<Stage>) {
    let p = s.palette();
    s.row(
        "one-shot entrances (Replay plays them again)",
        [
            cell("arrive 8 px", motion::arrive(chip("arrive", p), s.id("arrive"), 8.)),
            cell(
                "rise",
                motion::rise(chip("rise", p), s.id("rise"), std::time::Duration::ZERO),
            ),
            cell("pop", motion::pop(chip("pop", p), s.id("pop"))),
            cell("fade_in", motion::fade_in(chip("fade_in", p), s.id("fade-in"))),
            cell("slide_in", motion::slide_in(chip("slide_in", p), s.id("slide-in"))),
            cell(
                "fade_out (ends hidden)",
                div()
                    .w(px(90.))
                    .h(px(36.))
                    .child(motion::fade_out(chip("fade_out", p), s.id("fade-out"))),
            ),
        ],
    );
}

pub fn presence(s: &mut Sheet, _: &mut Window, cx: &mut Context<Stage>) {
    let p = s.palette();
    let open = shown(s);
    let menu = motion::presence("gallery-menu", open, cx).map(|phase| {
        phase.menu(
            "gallery-menu",
            8.,
            menu_box("presence-menu", 220., p)
                .child(menu_row("a", "Opus".into(), None, true, p))
                .child(menu_row("b", "Sonnet".into(), None, false, p)),
        )
    });
    s.block(
        if open {
            "presence: open (Replay closes)"
        } else {
            "presence: closed (Replay opens)"
        },
        div().h(px(110.)).children(menu),
    );
}

pub fn reveal(s: &mut Sheet, _: &mut Window, _: &mut Context<Stage>) {
    let p = s.palette();
    let open = shown(s);
    let body = v_flex()
        .gap(px(6.))
        .child(chip("The area grows to its content's height", p))
        .child(chip("and shrinks back to none", p))
        .into_any_element();
    s.block(
        if open {
            "reveal: open (Replay folds it)"
        } else {
            "reveal: folded (Replay opens)"
        },
        v_flex()
            .w(px(360.))
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(nexus_desktop_ui::buttons::disclosure("reveal-chevron", open, p.muted))
                    .child("disclosure"),
            )
            .child(motion::reveal("reveal-area", open, Some(body))),
    );
    s.block(
        "reveal_width",
        h_flex()
            .h(px(40.))
            .child(chip("before", p))
            .child(motion::reveal_width(
                "reveal-width",
                open,
                Some(chip("comes and goes", p).into_any_element()),
            ))
            .child(chip("after", p)),
    );
}

pub fn tween(s: &mut Sheet, _: &mut Window, _: &mut Context<Stage>) {
    let p = s.palette();
    let target = if shown(s) { 1. } else { 0. };
    let track = |id: &'static str, tween: motion::Tween| {
        div().w(px(320.)).h(px(24.)).rounded(px(6.)).bg(p.hover).child(
            div()
                .h_full()
                .rounded(px(6.))
                .bg(p.primary)
                .with_tween(id, target, tween, |bar, t| bar.w(px(40. + 280. * t))),
        )
    };
    s.row(
        "with_tween: turns around from where it is (Replay flips the target)",
        [
            cell(
                "COLLAPSE, ease_out",
                track("tw-collapse", motion::Tween::new(motion::COLLAPSE, motion::ease_out)),
            ),
            cell(
                "PANEL, ease_out",
                track("tw-panel", motion::Tween::new(motion::PANEL, motion::ease_out)),
            ),
            cell(
                "HOVER, standard",
                track("tw-hover", motion::Tween::new(motion::HOVER, motion::standard)),
            ),
        ],
    );
    s.row(
        "fade_to",
        [cell(
            "opacity to the target",
            motion::fade_to(chip("fades", p), "fade-to", if shown(s) { 1. } else { 0.2 }),
        )],
    );
}

pub fn loops(s: &mut Sheet, _: &mut Window, cx: &mut Context<Stage>) {
    let p = s.palette();
    let dots = s.keep("typing", || cx.new(|_| motion::TypingDots));
    let mark = s.keep("spinning", || {
        cx.new(|_| motion::SpinningMark::new(32., motion::Arrival::new()))
    });
    s.row(
        "loops",
        [
            cell(
                "shimmer",
                motion::shimmer("shimmer", "Reading the gallery's stories…", p.muted, p.foreground),
            ),
            cell("thinking", motion::thinking("thinking", 3, p)),
            cell("TypingDots", dots),
            cell("SpinningMark", mark),
            cell("breathing_mark", motion::breathing_mark("breathing", 24., p.foreground)),
            cell("dot_strip", motion::dot_strip("dots", 120., 16., p.muted)),
        ],
    );
}
