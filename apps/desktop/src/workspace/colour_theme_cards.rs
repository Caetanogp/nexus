//! Appearance's colour themes: Nexus, Graphite, Paper, Harbor and the person's imported themes, from
//! their account (`colour_theme_account`). Each card is a window in miniature in that theme's colours, for each mode
//! the theme has; Nexus shows its light and dark. Picking one wears it at once and keeps it on the account, so web and
//! the person's other devices wear it too, or on this computer only while theme sync is off. System, Light and Dark
//! stay this computer's own choice, as on web.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::colour_theme;
use nexus_desktop_ui::colour_theme_account::{Account, Choice};

use super::super::super::Workspace;
use super::{shell, split, whole};
use crate::palette::Palette;

/// Each card's focus id: Nexus, three built-ins and up to eight imported (`colour_theme_account::MAX_IMPORTED`).
const IDS: [&str; 12] = [
    "colour-theme-0",
    "colour-theme-1",
    "colour-theme-2",
    "colour-theme-3",
    "colour-theme-4",
    "colour-theme-5",
    "colour-theme-6",
    "colour-theme-7",
    "colour-theme-8",
    "colour-theme-9",
    "colour-theme-10",
    "colour-theme-11",
];

/// Cards in a row, as the System, Light and Dark row is wide.
const PER_ROW: usize = 4;

/// The account's colour themes in rows of four, the worn one picked.
pub(in crate::workspace) fn render_colour(
    account: &Account,
    palette: Palette,
    fields: &crate::settings_fields::SettingsFields,
    cx: &mut Context<Workspace>,
) -> Div {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    for (ix, choice) in account.choices().into_iter().take(IDS.len()).enumerate() {
        let picked = choice.id == account.selected;
        row.push(card(ix, choice, picked, palette, fields, cx).into_any_element());
        if row.len() == PER_ROW {
            rows.push(std::mem::take(&mut row));
        }
    }
    if !row.is_empty() {
        // Empty slots keep the last row's cards as wide as the others.
        row.resize_with(PER_ROW, || div().flex_1().into_any_element());
        rows.push(row);
    }
    v_flex().w_full().max_w(px(720.)).gap(px(12.)).children(
        rows.into_iter()
            .map(|cards| h_flex().w_full().gap(px(12.)).children(cards)),
    )
}

fn card(
    ix: usize,
    choice: Choice,
    picked: bool,
    palette: Palette,
    fields: &crate::settings_fields::SettingsFields,
    cx: &mut Context<Workspace>,
) -> Stateful<Div> {
    let focus = fields.focus(IDS[ix], cx);
    let (id, key_id) = (choice.id.clone(), choice.id.clone());
    shell(
        ("settings-colour-theme", ix),
        &focus,
        preview(&choice),
        choice.name.into(),
        picked,
        palette,
    )
    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
            this.set_colour_theme(&key_id, cx);
            cx.stop_propagation();
        }
    }))
    .on_click(cx.listener(move |this, _, _, cx| this.set_colour_theme(&id, cx)))
}

/// The theme's windows: one per mode it has, on Nexus's own palette; Nexus's light and dark for Nexus.
fn preview(choice: &Choice) -> Div {
    let nexus = (Palette::nexus(false), Palette::nexus(true));
    let Some(theme) = &choice.theme else {
        return split(nexus.0, nexus.1);
    };
    let light = theme.light.is_some().then(|| colour_theme::paint(nexus.0, theme));
    let dark = theme.dark.is_some().then(|| colour_theme::paint(nexus.1, theme));
    match (light, dark) {
        (Some(light), Some(dark)) => split(light, dark),
        (Some(one), None) | (None, Some(one)) => whole(one),
        (None, None) => split(nexus.0, nexus.1),
    }
}
