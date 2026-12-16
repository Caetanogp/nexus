//! The pieces of a permission request card, shared by a session's tray and a side chat's: the request's row, its
//! folder, reason, exact text and error, the remembered rule, the footer, and the tray's header. The app wires the
//! clicks (`permission_queue.rs`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::buttons::{glyph, permission_button, permission_footer};
use crate::message_text::MessageText;
use crate::palette::Palette;

/// The Allow label. Same text as `nexus_desktop_models::permission_rules::ALLOW`; ui can't depend on models.
const ALLOW: &str = "Allow";

/// The primary dot before the tray's title.
pub fn needs_dot(palette: Palette) -> Div {
    div()
        .size(px(14.))
        .flex_none()
        .rounded_full()
        .bg(palette.primary.opacity(0.14))
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(8.)).rounded_full().bg(palette.primary))
}

/// A request's row: its chevron, its tool's icon, what it runs in mono, and "Sending…" while it is answered. The open
/// request's row is the card's title instead: the agent's mark and what it wants (`title`); its command shows below.
pub fn request_head(
    request_id: &str,
    tool: &str,
    summary: &str,
    title: Option<(AnyElement, String)>,
    open: bool,
    busy: bool,
    palette: Palette,
) -> Stateful<Div> {
    let (mark, label) = match title {
        Some((mark, title)) => (
            mark,
            div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(title),
        ),
        None => (
            glyph(crate::fold_rows::tool_icon(tool), palette.icon).into_any_element(),
            div()
                .font_family("Geist Mono")
                .text_size(px(13.))
                .child(if summary.is_empty() {
                    tool.to_string()
                } else {
                    summary.to_string()
                }),
        ),
    };
    h_flex()
        .id(SharedString::from(format!("permission-{request_id}")))
        .min_h(px(32.))
        .px(px(6.))
        .rounded(px(6.))
        .hover(|style| style.bg(palette.hover))
        .gap(px(8.))
        .cursor_pointer()
        .child(glyph(
            if open {
                Lucide::ChevronDown
            } else {
                Lucide::ChevronRight
            },
            palette.faint,
        ))
        .child(mark)
        .child(label.flex_1().min_w(px(0.)).truncate())
        .when(busy, |row| {
            row.child(div().text_size(px(12.)).text_color(palette.muted).child("Sending…"))
        })
}

/// The folder a request runs in, under its row.
pub fn request_folder(request_id: &str, cwd: String, palette: Palette) -> Div {
    div()
        .pl(px(50.))
        .mt(px(-6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(palette.faint)
        .child(MessageText::new(
            SharedString::from(format!("permission-folder-{request_id}")),
            cwd,
        ))
}

/// Why the agent asks, in its own words.
pub fn request_reason(request_id: &str, reason: String, palette: Palette) -> Div {
    div()
        .px(px(6.))
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(palette.muted)
        .child(MessageText::new(
            SharedString::from(format!("permission-reason-{request_id}")),
            reason,
        ))
}

/// The exact command, or the full request, in mono, with its copy button at the right.
pub fn exact_request(request_id: &str, exact: String, palette: Palette) -> Div {
    let copy = exact.clone();
    h_flex()
        .items_start()
        .py(px(8.))
        .px(px(12.))
        .gap(px(8.))
        .rounded(px(6.))
        .bg(palette.sidebar)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(13.))
                .line_height(px(20.))
                .font_family("Geist Mono")
                .child(MessageText::new(
                    SharedString::from(format!("permission-exact-{request_id}")),
                    exact,
                )),
        )
        .child(
            div()
                .id(SharedString::from(format!("permission-copy-{request_id}")))
                .flex_none()
                .pt(px(2.))
                .cursor_pointer()
                .child(glyph(Lucide::Copy, palette.icon))
                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
        )
}

/// Why the last answer to a request failed.
pub fn request_error(request_id: &str, error: String, palette: Palette) -> Div {
    div()
        .text_size(px(12.))
        .text_color(palette.destructive)
        .child(MessageText::new(
            SharedString::from(format!("permission-error-{request_id}")),
            error,
        ))
}

/// The row that holds a request's decisions, wrapping when the pane is narrow (the side chat's card).
pub fn request_actions() -> Div {
    h_flex().max_w(relative(1.)).flex_wrap().justify_end().gap(px(8.))
}

/// The open request's summary over the tray's footer and its decisions (`request_actions`), in the side chat.
pub fn request_footer(summary: String, actions: Div, palette: Palette) -> Div {
    v_flex()
        .debug_selector(|| "permission-actions".into())
        .flex_none()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(12.))
                .text_color(palette.muted)
                .truncate()
                .child(summary),
        )
        .child(permission_footer("Allows this exact request once.", actions, palette))
}

/// The card's decisions in the canon's order (Allow, Allow for this session, Deny), wrapping when the pane is narrow.
pub fn card_actions() -> Div {
    h_flex().max_w(relative(1.)).flex_wrap().gap(px(8.))
}

/// The tray's footer: the open request's location line, then its decisions (`card_actions`).
pub fn card_footer(place: String, actions: Div, palette: Palette) -> Div {
    v_flex()
        .debug_selector(|| "permission-actions".into())
        .flex_none()
        .gap(px(8.))
        .pt(px(12.))
        .border_t_1()
        .border_color(palette.border)
        .child(
            div()
                .text_size(px(12.))
                .text_color(palette.muted)
                .truncate()
                .child(place),
        )
        .child(actions)
}

/// Allow with its key: Enter on the focused button allows (`approval_keys.rs`).
pub fn allow_button(id: SharedString, enabled: bool, palette: Palette) -> Stateful<Div> {
    permission_button(id, ALLOW, true, enabled, palette).gap(px(6.)).child(
        div()
            .text_size(px(11.))
            .text_color(palette.primary_foreground.opacity(0.7))
            .child("↵"),
    )
}

/// A rule Allow always… offers: what it allows, where, and its button.
pub fn remember_rule(title: String, scope: impl Into<SharedString>, button: impl IntoElement, palette: Palette) -> Div {
    let scope = scope.into();
    v_flex()
        .gap(px(8.))
        .py(px(8.))
        .px(px(12.))
        .rounded(px(6.))
        .bg(palette.sidebar)
        .child(div().text_size(px(13.)).child(title))
        .child(div().text_size(px(12.)).text_color(palette.muted).child(scope))
        .child(button)
}

/// The tray's header: its title, and Review or Close beside it.
pub fn needs_header(
    toggle: Stateful<Div>,
    shown: bool,
    label: String,
    review: Option<Stateful<Div>>,
    palette: Palette,
) -> Div {
    h_flex()
        .w_full()
        .gap(px(8.))
        .child(
            toggle
                .flex_1()
                .min_w(px(0.))
                .h(px(24.))
                .gap(px(8.))
                .cursor_pointer()
                .child(glyph(
                    if shown {
                        Lucide::ChevronDown
                    } else {
                        Lucide::ChevronRight
                    },
                    palette.icon,
                ))
                .child(needs_dot(palette))
                .child(
                    div()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label),
                ),
        )
        .children(review)
}
