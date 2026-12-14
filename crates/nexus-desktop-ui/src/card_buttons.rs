//! The frame, head, buttons and reason box of a Code session's cards (questions, approvals, plans) and on queued chips.

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use gpui_kit::assets::IconName as Lucide;
use nexus_workbench::event::PermissionMode;

use crate::buttons::glyph;
use crate::palette::Palette;

/// A control that takes the keyboard: a button for screen readers, a stop on Tab, and a `ring` border while focused
/// from the keyboard. The connection cards and the model panel's segments use it.
pub fn focusable_control(control: Stateful<Div>, ring: Hsla) -> Stateful<Div> {
    control
        .role(Role::Button)
        .tab_index(0)
        .border_1()
        .focus_visible(move |style| style.border_color(ring))
}

/// The optional text sent with Deny or No, keep planning (`.wb-reason`).
pub fn reason_field(state: &Entity<InputState>, palette: Palette) -> impl IntoElement {
    div()
        .flex_1()
        .min_w(px(0.))
        .h(px(30.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .border_1()
        .border_color(palette.border)
        .bg(palette.background)
        .text_size(px(13.))
        .child(Input::new(state).appearance(false))
}

/// A card's button (`.head-action`): plain, or filled for the main answer; faded while it cannot answer.
pub fn answer_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
    palette: Palette,
) -> Stateful<Div> {
    answer_button_with(id, None, label, primary, enabled, palette)
}

/// `answer_button` with a glyph before its words, such as the editor's Stop and send (`message_editor.rs`).
pub fn answer_button_with(
    id: impl Into<ElementId>,
    lead: Option<AnyElement>,
    label: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
    palette: Palette,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    h_flex()
        .id(id)
        .flex_none()
        .h(px(30.))
        .px(px(12.))
        .gap(px(4.))
        .rounded(px(8.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .map(|button| {
            if primary {
                button.bg(palette.primary).text_color(palette.primary_foreground)
            } else {
                button
                    .border_1()
                    .border_color(palette.border)
                    .text_color(palette.foreground)
            }
        })
        .map(|button| {
            if !enabled {
                button.opacity(0.4)
            } else if primary {
                button
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.88))
                    .active(|style| style.opacity(0.72))
            } else {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .active(|style| style.opacity(0.72))
            }
        })
        .children(lead)
        .child(label)
}

/// A small text button on a queued chip.
pub fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    palette: Palette,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .flex_none()
        .px(px(6.))
        .py(px(2.))
        .rounded(px(6.))
        .text_size(px(12.5))
        .text_color(if primary { palette.foreground } else { palette.muted })
        .when(primary, |button| button.font_weight(FontWeight::MEDIUM))
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
        .child(label)
}

/// The permission mode's icon in the effort menu's row.
pub fn mode_icon(mode: PermissionMode) -> Lucide {
    match mode {
        PermissionMode::Default => Lucide::Lock,
        PermissionMode::AcceptEdits => Lucide::Pencil,
        PermissionMode::Auto => Lucide::ShieldCheck,
        PermissionMode::Plan => Lucide::Map,
        PermissionMode::BypassPermissions => Lucide::ShieldOff,
    }
}

/// A dock card (`.composer.wb-approval`): a question, a plan, a secret.
pub fn card(palette: Palette) -> Div {
    v_flex()
        .w_full()
        .p(px(16.))
        .gap(px(10.))
        .rounded(px(16.))
        .bg(palette.raised)
        .border_1()
        .border_color(palette.faint)
}

/// A dock card's head: its icon and title.
pub fn card_head(icon: Lucide, title: String, palette: Palette) -> impl IntoElement {
    h_flex()
        .gap(px(8.))
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .child(glyph(icon, palette.foreground))
        .child(title)
}
