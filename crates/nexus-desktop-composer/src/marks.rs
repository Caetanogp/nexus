//! The model makers' marks, and the rows and chips that show a model with its mark: the session toolbar's model chip
//! and a model menu's marked row.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_services::model::maker_name;
use nexus_desktop_ui::palette::Palette;

/// Draws a brand mark, or a neutral chip when the key has no artwork.
pub fn maker_mark(maker: &str, size: f32, palette: Palette) -> AnyElement {
    match nexus_desktop_ui::assets::mark(maker, palette.dark) {
        Some(nexus_desktop_ui::assets::Mark::Colored { path, inset }) => {
            nexus_desktop_ui::logo::colored_mark(path, size, inset).into_any_element()
        }
        Some(nexus_desktop_ui::assets::Mark::Tinted(path)) => {
            let ink = if maker == "nexus" {
                palette.foreground
            } else if path.as_ref() == nexus_desktop_ui::assets::MARK_STAND_IN {
                palette.strong
            } else {
                nexus_desktop_ui::assets::mark_color(maker).unwrap_or(palette.strong)
            };
            svg()
                .path(path)
                .size(px(size))
                .flex_none()
                .text_color(ink)
                .into_any_element()
        }
        None => div()
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .bg(palette.selected)
            .text_size(px((size * 0.64).round()))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.muted)
            .child(maker_initial(maker))
            .into_any_element(),
    }
}

/// The maker's first letter, for a maker with no artwork.
pub fn maker_initial(maker: &str) -> String {
    maker_name(maker).chars().take(1).flat_map(char::to_uppercase).collect()
}

/// The model in a session's toolbar, with its mark and name.
pub fn chip(id: &'static str, maker: Option<&str>, label: SharedString, open: bool, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .h(px(26.))
        .px(px(3.))
        .gap(px(5.))
        .when_some(maker, |chip, maker| chip.child(maker_mark(maker, 14., palette)))
        .rounded(px(6.))
        .text_size(px(13.))
        .text_color(palette.foreground)
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .when(open, |chip| chip.bg(palette.hover))
        // Cut at 160px; the full name shows in a tooltip only then.
        .child(
            div()
                .min_w_0()
                .max_w(px(160.))
                .truncate()
                .child(nexus_desktop_ui::tooltip::truncated("chip-label", label)),
        )
}

/// What a session's model chip shows: "[mark] Opus 5.5 High", the model bright and the effort quieter.
pub struct ModelChipLook {
    /// The maker's mark key (the agent's, for a coding agent).
    pub maker: &'static str,
    pub model: SharedString,
    /// The effort's words, when the model takes one ("High · Fast").
    pub effort: Option<SharedString>,
    /// A mode other than the agent's default: its icon, and whether it runs free of asks.
    pub shield: Option<(gpui_kit::assets::IconName, bool)>,
    /// A pick waits for the next turn or run: the chip fades.
    pub waiting: bool,
    pub open: bool,
}

/// The model chip of a session's strip, and of a bot's. Its caller adds the hover and what a click opens. The effort's
/// debug selector is `{id}-effort`.
pub fn model_chip(id: &'static str, look: ModelChipLook, palette: Palette) -> Stateful<Div> {
    chip(id, Some(look.maker), look.model, look.open, palette)
        .min_w_0()
        .flex_shrink(1.)
        .when_some(look.effort, |chip, effort| {
            chip.child(
                div()
                    .flex_none()
                    .debug_selector(move || format!("{id}-effort"))
                    .text_color(palette.muted)
                    .child(effort),
            )
        })
        .when_some(look.shield, |chip, (icon, risky)| {
            chip.child(
                gpui_kit::component::Icon::new(icon)
                    .size(px(13.))
                    .flex_none()
                    .text_color(if risky { palette.destructive } else { palette.muted }),
            )
        })
        .when(look.waiting, |chip| chip.opacity(0.6))
}

pub fn menu_row_with_mark(
    id: impl Into<ElementId>,
    label: SharedString,
    hint: Option<SharedString>,
    picked: bool,
    maker: Option<&str>,
    palette: Palette,
) -> Stateful<Div> {
    let mark = maker.map(|maker| maker_mark(maker, 13., palette));
    nexus_desktop_ui::menu::menu_row_marked(id, label, hint, picked, mark, palette)
}
