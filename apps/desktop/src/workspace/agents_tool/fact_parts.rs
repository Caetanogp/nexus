//! The parts the Overview is drawn from: the fold head every section and fact shares, a headline number, a bar split
//! into slices, and a legend row.
use super::rows::tabular;
use crate::motion::TweenExt as _;
use crate::palette::Palette;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

/// A fold's details start under its label: the head's inset, chevron and gap.
pub(in crate::workspace) const DETAILS_INSET: f32 = 30.;

/// A fold's head, the same for the Overview's sections and the dock's facts: a 28 px row with one chevron that turns a
/// quarter as it opens (`COLLAPSE`, `ease_out`), a 12.5 px medium label, the summary on the right in `faint`, and an
/// optional 22 px action after it. The caller adds the click; an action stops its own click from folding.
pub(in crate::workspace) fn fold_head(
    id: SharedString,
    label: SharedString,
    open: bool,
    summary: Option<AnyElement>,
    action: Option<AnyElement>,
    p: Palette,
) -> Stateful<Div> {
    let chevron = crate::pages::ui::icon(gpui_kit::assets::IconName::ChevronRight, p.icon)
        .size(px(14.))
        .flex_none()
        .with_tween(
            SharedString::from(format!("{id}-chevron")),
            if open { 0.25 } else { 0. },
            crate::motion::Tween::new(crate::motion::COLLAPSE, crate::motion::ease_out),
            |icon, quarter| icon.transform(Transformation::rotate(percentage(quarter))),
        );
    let selector = id.clone();
    h_flex()
        .id(id)
        .debug_selector(move || selector.to_string())
        .flex_none()
        .w_full()
        .h(px(28.))
        .pl_2()
        .pr(px(if action.is_some() { 3. } else { 8. }))
        .gap_2()
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|style| style.bg(p.hover))
        .child(chevron)
        .child(
            div()
                .flex_none()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.foreground)
                .child(label),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w(px(0.))
                .justify_end()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(12.))
                .font_features(tabular())
                .text_color(p.faint)
                .children(summary),
        )
        .children(action)
}

/// The fact's total: a 15 px number, what it counts in `faint`, and an optional note at the right.
pub(super) fn headline(total: String, unit: String, right: Option<(String, Hsla)>, p: Palette) -> impl IntoElement {
    h_flex()
        .w_full()
        .items_baseline()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::MEDIUM)
                .font_features(tabular())
                .text_color(p.foreground)
                .child(total),
        )
        .child(div().text_size(px(12.)).text_color(p.faint).child(unit))
        .children(right.map(|(note, color)| {
            div()
                .ml_auto()
                .text_size(px(12.))
                .font_features(tabular())
                .text_color(color)
                .child(note)
        }))
}

/// A 6 px bar on the `border` track, one slice per share (0 to 1), 1 px apart.
pub(super) fn split_bar(id: &'static str, slices: &[(f32, Hsla)], p: Palette) -> Stateful<Div> {
    let mut bar = h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .w_full()
        .h(px(6.))
        .gap(px(1.))
        .rounded_full()
        .overflow_hidden()
        .bg(p.border);
    for (share, color) in slices {
        bar = bar.child(div().h_full().w(relative(*share)).bg(*color));
    }
    bar
}

/// One legend row: a 6 px dot in its slice's color, the label in `muted`, the amount, and its share in `faint`.
pub(super) fn legend_row(color: Hsla, label: String, amount: String, share: String, p: Palette) -> impl IntoElement {
    h_flex()
        .w_full()
        .h(px(22.))
        .gap_2()
        .child(div().flex_none().size(px(6.)).rounded_full().bg(color))
        .child(div().flex_1().min_w(px(0.)).truncate().text_color(p.muted).child(label))
        .child(
            div()
                .flex_none()
                .font_features(tabular())
                .text_color(p.foreground)
                .child(amount),
        )
        .child(
            div()
                .flex_none()
                .w(px(40.))
                .text_right()
                .text_size(px(11.5))
                .font_features(tabular())
                .text_color(p.faint)
                .child(share),
        )
}

/// One row of a fact's grid: an 84 px label in `faint`, then the value.
pub(super) fn grid_row(label: &'static str, value: impl IntoElement, p: Palette) -> Div {
    h_flex()
        .w_full()
        .min_h(px(22.))
        .gap_3()
        .child(
            div()
                .flex_none()
                .w(px(84.))
                .text_size(px(12.))
                .text_color(p.faint)
                .child(label),
        )
        .child(h_flex().flex_1().min_w(px(0.)).gap(px(6.)).child(value))
}

/// A grid value: a 14 px icon in `icon`, then the text, mono for paths and names, `faint` when it is gone.
pub(super) fn grid_value(
    icon: Option<gpui_kit::assets::IconName>,
    text: String,
    mono: bool,
    quiet: bool,
    p: Palette,
) -> Div {
    h_flex()
        .flex_1()
        .min_w(px(0.))
        .gap(px(6.))
        .children(icon.map(|icon| crate::pages::ui::icon(icon, p.icon).size(px(14.)).flex_none()))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .when(mono, |text| text.font_family(crate::pages::ui::MONO).text_size(px(12.)))
                .text_color(if quiet { p.faint } else { p.foreground })
                .child(text),
        )
}

/// A quiet line under a fact: how it was measured or who reports it.
pub(super) fn hint(text: &'static str, p: Palette) -> impl IntoElement {
    div().text_size(px(12.)).text_color(p.faint).child(text)
}
