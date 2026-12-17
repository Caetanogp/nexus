//! The page buttons and their parts: the control height, the focus ring, the soft lift and the three button kinds
//! (filled, secondary, quiet). Settings, the command tray and every other page draw their buttons with these.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::palette::Palette;

/// The height of every button and text field on a page.
pub const CONTROL_HEIGHT: f32 = 28.;

/// The fill of a picked chip or segment: a step above `selected`, so it reads in dark where `hover` and `selected`
/// are a shade apart.
pub fn thumb(palette: Palette) -> Hsla {
    palette.thumb
}

/// A soft drop under a filled surface in light; nothing in dark, where the fill alone lifts it.
pub fn lift(palette: Palette) -> Vec<BoxShadow> {
    if palette.dark {
        Vec::new()
    } else {
        vec![BoxShadow {
            color: black().opacity(0.06),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        }]
    }
}

/// Keyboard focus for a page control. GPUI synthesizes clicks from Enter and Space for focused elements.
/// A ring outside the bounds keeps layout stable, including the 33px switch.
pub fn focusable(control: Stateful<Div>, palette: Palette) -> Stateful<Div> {
    control.tab_index(0).focus_visible(move |style| {
        style.shadow(vec![BoxShadow {
            color: palette.muted,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(2.),
            inset: false,
        }])
    })
}

/// A pressed button's opacity: the dip that shows the press landed. A disabled button has no pressed state.
pub const PRESSED: f32 = 0.8;

/// A button's shape, 28px tall, with no fill or hover yet.
pub fn button_base(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    h_flex()
        .id(id)
        .flex_none()
        .h(px(CONTROL_HEIGHT))
        .px(px(12.))
        .justify_center()
        .rounded(px(crate::tokens::radius::CONTROL))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .child(text.into())
}

/// A secondary button: a soft fill that deepens on hover.
pub fn button(id: impl Into<ElementId>, text: impl Into<SharedString>, palette: Palette) -> Stateful<Div> {
    // `selected` in dark, so the fill still reads on a raised card; the soft grey in light.
    focusable(button_base(id, text), palette)
        .bg(if palette.dark { palette.selected } else { palette.hover })
        .text_color(palette.foreground)
        .hover(|style| style.bg(thumb(palette)))
        .active(|style| style.opacity(PRESSED))
}

/// A quiet button inside a row: text only until hovered. Set its text color after for a red one.
pub fn ghost_button(id: impl Into<ElementId>, text: impl Into<SharedString>, palette: Palette) -> Stateful<Div> {
    focusable(button_base(id, text), palette)
        .text_color(palette.muted)
        .hover(|style| style.bg(palette.hover))
        .active(|style| style.opacity(PRESSED))
}

/// The page's main action, filled.
pub fn primary_button(id: impl Into<ElementId>, text: impl Into<SharedString>, palette: Palette) -> Stateful<Div> {
    focusable(h_flex().id(id), palette)
        .flex_none()
        .h(px(CONTROL_HEIGHT))
        .px(px(12.))
        .justify_center()
        .rounded(px(crate::tokens::radius::CONTROL))
        .bg(palette.primary)
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.primary_foreground)
        .cursor_pointer()
        .hover(|style| style.opacity(0.9))
        .active(|style| style.opacity(PRESSED))
        .child(text.into())
}

/// A small icon in the given color, for rows and buttons drawn by hand.
pub fn glyph(name: impl Into<Icon>, color: Hsla) -> Icon {
    Icon::new(name).size(px(14.)).text_color(color)
}

/// A state's mark at `size`: `glyph`, except the loader turns, since a still one reads as stuck. `id` keeps the turn
/// across frames; it is local to the nearest parent with an id.
pub fn status_glyph(id: impl Into<ElementId>, name: Lucide, color: Hsla, size: Pixels) -> AnyElement {
    let spins = matches!(name, Lucide::LoaderCircle);
    let icon = glyph(name, color).size(size);
    if !spins {
        return icon.into_any_element();
    }
    icon.with_animation(
        id,
        Animation::new(std::time::Duration::from_millis(1000))
            .repeat()
            .with_max_fps(crate::motion::LOOP_FPS),
        |icon, turn| icon.transform(Transformation::rotate(percentage(turn))),
    )
    .into_any_element()
}

/// The chevron of a group that folds: pointing right while closed, turning down as it opens (Zeron's `COLLAPSE`).
/// `id` keeps its turn across frames; it is local to the row it sits in.
pub fn disclosure(id: impl Into<ElementId>, open: bool, color: Hsla) -> impl IntoElement {
    use crate::motion::{self, TweenExt as _};
    glyph(gpui_kit::assets::IconName::ChevronRight, color).with_tween(
        id,
        if open { 1. } else { 0. },
        motion::Tween::new(motion::COLLAPSE, motion::ease_out),
        |icon, turn| icon.rotate(radians(std::f32::consts::FRAC_PI_2 * turn)),
    )
}

/// What "Write it" says on its button, while it writes, and in its tooltip: the Nexus app's `WRITE_IT`.
pub const LABEL: &str = "Write it";
pub const BUSY: &str = "Writing…";
pub const TITLE: &str =
    "Draft it from the changes with a model, through Nexus Gateway. You can edit it before sending.";

/// The quiet button beside a form's submit, as the Nexus app's `wb-draft-write`.
pub fn write_button(
    id: &'static str,
    drafting: bool,
    enabled: bool,
    reason: Option<&'static str>,
    palette: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(px(13.))
        .text_color(palette.muted)
        .when(!enabled, |button| button.opacity(0.5))
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
        })
        .tooltip(move |window, cx| Tooltip::new(reason.unwrap_or(TITLE)).build(window, cx))
        .child(if drafting { BUSY } else { LABEL })
}

/// A 22 px square ✕ or pencil on a dock row, as the queue's rows and the queued-edit head draw it.
pub fn small_icon_button(id: impl Into<ElementId>, icon: Lucide, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .child(Icon::new(icon).size(px(13.)).text_color(palette.muted))
}

/// Permission actions share one size and outline; only the affirmative action gets the primary fill.
pub fn permission_button(
    id: impl Into<ElementId>,
    text: &'static str,
    primary: bool,
    enabled: bool,
    palette: Palette,
) -> Stateful<Div> {
    button_base(id, text)
        .h(px(32.))
        .border_1()
        .border_color(if primary { palette.primary } else { palette.border })
        .bg(if primary { palette.primary } else { palette.background })
        .text_color(if primary {
            palette.primary_foreground
        } else {
            palette.foreground
        })
        .when(primary, |button| button.px(px(14.)))
        .map(|button| {
            if enabled {
                focusable(button, palette)
                    .hover(move |style| {
                        if primary {
                            style.opacity(0.88)
                        } else {
                            style.bg(palette.hover)
                        }
                    })
                    .active(|style| style.opacity(0.72))
            } else {
                button.cursor_default().opacity(0.5)
            }
        })
}

/// Keep the action group together. The scope note wraps above it in a narrow pane.
pub fn permission_footer(note: &'static str, actions: Div, palette: Palette) -> Div {
    h_flex()
        .w_full()
        .flex_wrap()
        .gap(px(12.))
        .pt(px(12.))
        .border_t_1()
        .border_color(palette.border)
        .child(
            div()
                .flex_1()
                .min_w(px(160.))
                .text_size(px(12.))
                .text_color(palette.muted)
                .child(note),
        )
        .child(actions.flex_none().ml_auto())
}
