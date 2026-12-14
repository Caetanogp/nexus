//! "1. Question → answer": a row of the agent's questions, in the review card and in the answered receipt.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::buttons::glyph;
use crate::i18n::tr;
use crate::palette::Palette;

/// A receipt row's line height. Every part aligns to the top of its first line, and the arrow centres in one.
pub const RECEIPT_LINE: Pixels = px(20.);

/// "1. Question → answer", wrapping when long (the review and the answered receipt).
pub fn receipt_row(ix: usize, question: &str, answer: Option<String>, numbered: bool, palette: Palette) -> Div {
    // The number keeps its own narrow column. Beside it, the question wraps inside the card, and "→ answer" follows on
    // its line or under it. Every box may shrink below its text's width: GPUI measures text unwrapped, so a box at its
    // automatic minimum keeps the whole line and the card clips it.
    let answer = match answer {
        Some(answer) => div()
            .min_w_0()
            .text_color(palette.strong)
            .font_weight(FontWeight::MEDIUM)
            .child(answer),
        None => div()
            .min_w_0()
            .text_color(palette.destructive)
            .child(tr("Not answered")),
    };
    h_flex()
        .w_full()
        .items_start()
        .gap_x(px(8.))
        .px(px(8.))
        .py(px(5.))
        .rounded(px(8.))
        .text_size(px(13.))
        .line_height(RECEIPT_LINE)
        .when(numbered, |row| {
            row.child(
                div()
                    .flex_none()
                    .text_color(palette.faint)
                    .child(format!("{}.", ix + 1)),
            )
        })
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .items_start()
                .gap_x(px(8.))
                .gap_y(px(2.))
                .child(
                    div()
                        .debug_selector(|| "receipt-question".into())
                        .min_w_0()
                        .text_color(palette.muted)
                        .child(question.to_string()),
                )
                .child(
                    h_flex()
                        .debug_selector(|| "receipt-answer".into())
                        .min_w_0()
                        .items_start()
                        .gap_x(px(8.))
                        .child(
                            // An icon has no text baseline, so baseline alignment set the arrow on the text's
                            // baseline, below its middle. A box one line tall centres it on the answer's first line.
                            div()
                                .debug_selector(|| "receipt-arrow".into())
                                .flex_none()
                                .h(RECEIPT_LINE)
                                .flex()
                                .items_center()
                                .child(glyph(Lucide::ArrowRight, palette.faint).size(px(13.))),
                        )
                        .child(answer),
                ),
        )
}

#[cfg(test)]
#[path = "receipt_row_tests.rs"]
mod tests;
