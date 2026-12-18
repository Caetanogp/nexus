use super::*;
use crate::ui::buttons::focusable;
use gpui_kit::component::tooltip::Tooltip;

pub(super) fn canvas_color(p: Palette) -> Hsla {
    if p.dark { p.background } else { p.raised }
}

pub(super) fn rule(p: Palette) -> Div {
    div()
        .flex_none()
        .w(px(tokens::HAIRLINE))
        .h(px(16.))
        .bg(p.control_ring(false))
}

pub(super) fn horizontal(p: Palette) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .h(px(tokens::HAIRLINE))
        .bg(p.control_ring(false))
}

pub(super) fn tool(
    id: impl Into<SharedString>,
    icon: Lucide,
    hint: impl Into<SharedString>,
    p: Palette,
) -> Stateful<Div> {
    let hint = hint.into();
    focusable(h_flex().id(id.into()), p)
        .aria_label(hint.clone())
        .size(px(crate::ui::buttons::CONTROL_HEIGHT))
        .flex_none()
        .justify_center()
        .rounded(px(tokens::radius::CONTROL))
        .cursor_pointer()
        .text_color(p.icon)
        .hover(move |style| style.bg(p.hover).text_color(p.strong))
        .active(move |style| style.bg(p.selected))
        .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
        .child(glyph(icon, p.icon).size(px(15.)))
}

pub(super) fn label(text: impl Into<SharedString>, p: Palette) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(p.text_3())
        .truncate()
        .child(text.into())
}

pub(super) fn tag(text: impl Into<SharedString>, p: Palette) -> Div {
    div()
        .flex_none()
        .px(px(7.))
        .py(px(2.))
        .rounded(px(tokens::radius::CONTROL))
        .bg(p.hover)
        .text_color(p.text_2())
        .font_family(tokens::CODE_FONT)
        .text_size(px(11.))
        .line_height(px(15.))
        .child(text.into())
}

pub(super) fn avatar(name: &str, seed: &str, bot: bool, size: f32, p: Palette) -> Div {
    // Use the same hue for a person in the channel, their direct conversation and the face stack.
    let tint = Palette::route(nexus_desktop_core::presence::hue(seed) + 1);
    let tint = p
        .solid()
        .sidebar
        .blend(p.strong.opacity(0.08))
        .blend(tint.opacity(if p.dark { 0.26 } else { 0.14 }));
    let letters = initials(name);
    h_flex()
        .size(px(size))
        .flex_none()
        .justify_center()
        .when(!bot, |s| s.rounded_full().bg(tint).text_color(p.strong))
        .when(bot, |s| {
            s.rounded(px(tokens::ROW_RADIUS))
                .bg(p.primary)
                .font_family(tokens::CODE_FONT)
                .text_color(p.primary_foreground)
        })
        .text_size(px((size * 0.37).max(9.)))
        .line_height(px(size))
        .font_weight(FontWeight::MEDIUM)
        .child(if bot {
            name.chars().take(2).collect::<String>().to_lowercase()
        } else {
            letters
        })
}

pub(super) fn stack<'a>(people: impl Iterator<Item = (&'a str, &'a str)>, size: f32, p: Palette) -> Div {
    let mut stack = h_flex().flex_none();
    for (i, (name, id)) in people.take(4).enumerate() {
        stack = stack.child(
            div()
                .flex_none()
                .rounded_full()
                .when(i > 0, |d| d.ml(px(-6.)))
                .bg(canvas_color(p))
                .p(px(1.5))
                .child(avatar(name, id, false, size, p)),
        );
    }
    stack
}

pub(super) fn nav_row(id: impl Into<SharedString>, text: impl Into<SharedString>, p: Palette) -> Stateful<Div> {
    focusable(h_flex().id(id.into()), p)
        .aria_label(text.into())
        .relative()
        .flex_none()
        .w_full()
        .min_w_0()
        .h(px(tokens::ROW_HEIGHT))
        .px(px(9.))
        .gap(px(9.))
        .cursor_pointer()
        .rounded(px(tokens::ROW_RADIUS))
        .text_color(p.text_2())
        .text_size(px(13.5))
        .line_height(px(19.))
        .child(crate::motion::hover_fill("hover", p.hover, tokens::ROW_RADIUS))
        .hover(move |r| r.text_color(p.strong))
}

pub(super) fn nav_label(text: impl Into<SharedString>) -> Div {
    div().flex_1().min_w_0().truncate().child(text.into())
}
