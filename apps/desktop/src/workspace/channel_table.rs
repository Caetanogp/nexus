//! The layout of "Your organization" in Settings › Notifications: a head row of channels and rows of cells under it.
//! The head and every row build their channel cells with [`column`], with no gap between cells, so each head sits
//! over the centre of its cells. `settings_view.rs` fills the cells.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::*;

use super::glyph;
use crate::palette::Palette;

/// Each channel column's width: wide enough for the longest head, "This computer" with its icon.
pub(super) const COLUMN: f32 = 100.;
/// The text column's inset from the card's edge; a nested row (the month's report) adds one more.
const INSET: f32 = 16.;

/// One channel column's cell, its content centred.
pub(super) fn column(content: impl IntoElement) -> Div {
    h_flex().w(px(COLUMN)).flex_none().justify_center().child(content)
}

/// A channel column with nothing in it.
pub(super) fn empty_column() -> Div {
    div().w(px(COLUMN)).flex_none()
}

/// The head row: `lead` on the left (a save status, or "requires sign-in"), then one head per column.
pub(super) fn head(lead: Option<AnyElement>, columns: &[(&'static str, Lucide)], palette: Palette) -> Div {
    h_flex()
        .min_h(px(36.))
        .pl(px(INSET))
        .border_b_1()
        .border_color(palette.border)
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(h_flex().flex_1().min_w(px(0.)).children(lead))
        .children(columns.iter().map(|(label, icon)| {
            column(
                h_flex()
                    .gap(px(6.))
                    .whitespace_nowrap()
                    .child(glyph(*icon, palette.faint))
                    .child(*label),
            )
        }))
}

/// A topic's row: its text, then its cells. `nested` indents it under the row above.
pub(super) fn row(text: impl IntoElement, cells: impl IntoIterator<Item = Div>, nested: bool) -> Div {
    h_flex()
        .min_h(px(44.))
        .pl(px(if nested { INSET * 2. } else { INSET }))
        .py(px(12.))
        .items_center()
        .child(h_flex().flex_1().min_w(px(0.)).pr(px(INSET)).gap(px(8.)).child(text))
        .children(cells)
}

/// The hairline above a nested row: it starts at the nested row's text.
pub(super) fn nested_rule(palette: Palette) -> Div {
    div().h(px(1.)).ml(px(INSET * 2.)).bg(palette.border)
}

/// The card's last line: who gets what without a column of its own.
pub(super) fn footnote(text: &'static str, palette: Palette) -> Div {
    h_flex()
        .items_start()
        .gap(px(8.))
        .px(px(INSET))
        .py(px(10.))
        .border_t_1()
        .border_color(palette.border)
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(palette.faint)
        .child(glyph(Lucide::Inbox, palette.faint))
        .child(div().flex_1().min_w(px(0.)).child(text))
}

/// The footnote's text. The Push rule shows only while the table has a Push column.
pub(super) fn footnote_text(push_shown: bool) -> &'static str {
    if push_shown {
        "Your Inbox gets every topic. This computer gets a topic only while its Push is on."
    } else {
        "Your Inbox gets every topic."
    }
}

/// The column the month's report switch sits in: Email, the channel its copy names, or the first column without one.
pub(super) fn report_column(shown: &[&str]) -> usize {
    shown.iter().position(|channel| *channel == "email").unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{footnote_text, report_column};

    #[test]
    fn the_report_sits_in_the_email_column() {
        assert_eq!(report_column(&["email", "push"]), 0);
        assert_eq!(report_column(&["push", "email"]), 1);
        assert_eq!(report_column(&["push"]), 0);
    }

    #[test]
    fn the_footnote_names_push_only_with_a_push_column() {
        assert!(footnote_text(true).contains("Push"));
        assert!(!footnote_text(false).contains("Push"));
    }
}
