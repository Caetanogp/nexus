//! A transcript's plain lines, shared by a session (`code_view.rs`) and a side chat: the now line while the agent
//! works, an error with what the agent printed under it, and a notice between two hairlines.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_sessions::now_line::Now;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::format;
use nexus_desktop_ui::i18n::tr;
use nexus_desktop_ui::message_text::MessageText;
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;
use std::time::Instant;

/// The now line's drawing (`Workspace::render_working`). Starting: the live mark breathes beside the step, and a strip
/// of dots runs under the words. Generating: the 3D icon `turn` picks beside the live summary. Waiting: a pause mark.
/// A new summary rises in. Then the target in mono, for how long, and "Esc to stop" when `stoppable`.
pub fn working_line(
    now: Now,
    verb: SharedString,
    target: Option<String>,
    since: Instant,
    stoppable: bool,
    turn: u64,
    palette: Palette,
) -> AnyElement {
    let mark = match now {
        Now::Waiting => glyph(Lucide::CirclePause, palette.foreground).into_any_element(),
        Now::Starting => {
            motion::breathing_mark("now-line-breathing", motion::LIVE_MARK, palette.foreground).into_any_element()
        }
        Now::Generating => motion::solid(
            "now-line-solid",
            motion::Solid::pick(turn),
            motion::LIVE_MARK,
            palette.foreground,
        )
        .into_any_element(),
    };
    // Keyed by what it says, so each new summary rises in and the same one stays put.
    let key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (verb.as_ref(), target.as_deref()).hash(&mut hasher);
        hasher.finish()
    };
    let words = motion::arrive(
        div().min_w(px(0.)).truncate().child(verb),
        SharedString::from(format!("now-line-words-{key:x}")),
        6.,
    );
    let line = h_flex()
        .w_full()
        .h(px(28.))
        .gap(px(8.))
        .text_size(px(14.))
        .text_color(palette.muted)
        .child(
            div()
                .size(px(motion::LIVE_MARK))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(mark),
        )
        .child(
            div()
                .min_w(px(0.))
                .flex_shrink_0()
                .max_w(px(560.))
                .overflow_hidden()
                .child(words),
        )
        .when_some(target, |line, target| {
            line.child(
                div()
                    .min_w(px(0.))
                    .truncate()
                    .font_family("Geist Mono")
                    .text_size(px(13.))
                    .text_color(palette.foreground)
                    .child(target),
            )
        })
        .child(
            div()
                .flex_none()
                .text_size(px(13.))
                .text_color(palette.faint)
                .child(format!("· {}", format::elapsed_clock(since.elapsed()))),
        )
        .child(div().flex_1())
        .when(stoppable, |line| {
            line.child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child("Esc to stop"),
            )
        });
    if now != Now::Starting {
        return line.into_any_element();
    }
    // Under the step's words, as wide as a short line: the strip starts where the words do.
    v_flex()
        .w_full()
        .child(line)
        .child(div().pl(px(motion::LIVE_MARK + 8.)).child(motion::dot_strip(
            "now-line-strip",
            240.,
            8.,
            palette.foreground,
        )))
        .into_any_element()
}

/// The box a tool's output shows in: monospace on a raised ground.
pub fn output_box(palette: Palette) -> Div {
    div()
        .w_full()
        .px(px(12.))
        .py(px(8.))
        .rounded(px(nexus_desktop_ui::tokens::radius::CONTROL))
        .bg(palette.raised)
        .font_family("Geist Mono")
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(palette.muted)
}

/// An error, and what the agent printed under it in a tool output's box (`timeline-view.tsx`'s `wb-error`). A person
/// can select both and copy them, as the side pane's `error_note` allows, or copy both at once with Copy.
pub fn error_row(ix: usize, error: &str, detail: Option<&str>, palette: Palette) -> Div {
    with_copy(
        error_body(ix, error, detail, palette),
        error_copy(error, detail).into(),
        palette,
    )
}

/// What an error's Copy puts on the clipboard: the error, then what the agent printed under it.
fn error_copy(error: &str, detail: Option<&str>) -> String {
    match detail {
        Some(detail) => format!("{error}\n\n{detail}"),
        None => error.to_string(),
    }
}

/// An error's content beside its Copy (`code_block::copy_button`), at the top right.
pub fn with_copy(content: impl IntoElement, text: SharedString, palette: Palette) -> Div {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(8.))
        .child(div().flex_1().min_w(px(0.)).child(content))
        .child(nexus_desktop_ui::code_block::copy_button(text, palette))
}

fn error_body(ix: usize, error: &str, detail: Option<&str>, palette: Palette) -> Div {
    v_flex()
        .w_full()
        .gap(px(6.))
        .child(
            div()
                .debug_selector(|| "error-text".into())
                .text_sm()
                .text_color(palette.destructive)
                .child(MessageText::new(("error-text", ix), error.to_string())),
        )
        .when_some(detail, |column, detail| {
            column.child(
                output_box(palette)
                    .debug_selector(|| "error-detail".into())
                    .child(MessageText::new(("error-detail", ix), detail.to_string())),
            )
        })
}

/// The line where a session moved to another plan account. `name`: None when nothing here knows the account.
pub fn now_on(name: Option<&str>) -> String {
    match name {
        Some(name) => tr("Now on {account} · from this turn").replace("{account}", name),
        None => tr("Now on another account · from this turn").to_string(),
    }
}

/// A notice as a divider: its text between two hairlines. The text has its own box, allowed to shrink: unboxed, it keeps
/// one line as wide as the sentence and runs past the column. A long notice wraps between the lines, its lines starting
/// at the box's left edge: GPUI hit-tests a text's lines as if they start there, so a drag over a centred line would
/// select other characters than the ones under the pointer.
pub fn notice_row(ix: usize, notice: String, palette: Palette) -> AnyElement {
    div()
        .id(("notice", ix))
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        .py(px(6.))
        .text_size(px(12.))
        .text_color(palette.muted)
        .child(div().flex_1().min_w(px(16.)).h(px(1.)).bg(palette.border))
        .child(
            div()
                .debug_selector(|| "notice-text".into())
                .min_w(px(0.))
                .child(MessageText::new(("notice-text", ix), notice)),
        )
        .child(div().flex_1().min_w(px(16.)).h(px(1.)).bg(palette.border))
        .into_any_element()
}
