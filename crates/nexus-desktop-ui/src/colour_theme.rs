//! The person's colour theme: the one on their account (`GET /v1/theme`), the same copy web wears.
//!
//! A theme is colours per mode, in web's brand v5 token names, as the account stores them (lower-case hex). The rules
//! that check it (version and name, known tokens, colour syntax, readable text) are `nexus_theme_rules`'s, the server's
//! own, the same every app follows; the app checks the account's copy again and refuses the whole theme on any doubt,
//! so Nexus's own colours stay. This module
//! keeps what draws: the palette fields a token paints and the theme the windows wear.
//! A mode the theme leaves out keeps Nexus's look. While a theme covers a mode, its surfaces are flat: Transparency
//! does not apply, as web turns Frost off under a theme.
//!
//! Off unless `NEXUS_DESKTOP_THEMES=1` ([`enabled`]).

#[cfg(not(any(test, feature = "test-support")))]
use std::sync::RwLock;

use gpui_kit::Hsla;
use serde_json::Value;

use crate::palette::Palette;

pub use nexus_theme_rules::Colours;
pub use nexus_theme_rules::account::NEXUS;
/// A theme the app can wear: a light mode, a dark mode or both.
pub type ColourTheme = nexus_theme_rules::Theme;

/// The switch for account colour themes, off by default.
pub const SWITCH: &str = "NEXUS_DESKTOP_THEMES";

/// Whether the app wears the account's colour theme: `NEXUS_DESKTOP_THEMES=1`.
pub fn enabled() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(on) = FORCED.get() {
        return on;
    }
    std::env::var(SWITCH).is_ok_and(|value| value == "1")
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// A test's own answer for [`enabled`] on this thread, without touching the process's environment. `None`: the switch.
#[cfg(any(test, feature = "test-support"))]
pub fn force_enabled(on: Option<bool>) {
    FORCED.set(on);
}

/// A theme as the account keeps it (`{ version: 1, name, light?, dark? }`), or `None` when the server would refuse any
/// part of it.
pub fn parse(value: &Value) -> Option<ColourTheme> {
    nexus_theme_rules::account_theme::check(value)
        .ok()
        .map(|checked| checked.theme)
}

/// The theme the account's answer (`{ selected, imported }`) puts on: a built-in or one of the imported, or `None` for
/// Nexus's look, an unknown id, or a theme that does not check out.
pub fn from_account(answer: &Value) -> Option<ColourTheme> {
    crate::colour_theme_account::Account::read(answer)?.worn()
}

/// The Palette field a token paints.
type Field = fn(&mut Palette) -> &mut Hsla;

/// Each Palette field a token paints. Status, danger and route colours keep their meaning and are not here.
const FIELDS: &[(&str, Field)] = &[
    ("nx-bg", |p| &mut p.background),
    ("nx-bg-subtle", |p| &mut p.sidebar),
    ("nx-bg-raised", |p| &mut p.raised),
    ("nx-bg-raised", |p| &mut p.pop),
    ("popover", |p| &mut p.menu),
    ("nx-hover", |p| &mut p.hover),
    ("nx-hover", |p| &mut p.menu_hover),
    ("nx-control-on", |p| &mut p.selected),
    ("nx-control-on", |p| &mut p.thumb),
    ("nx-control-fill", |p| &mut p.control),
    ("nx-fill-strong", |p| &mut p.bubble),
    ("nx-fg", |p| &mut p.foreground),
    ("nx-fg", |p| &mut p.secondary),
    ("nx-fg-strong", |p| &mut p.strong),
    ("nx-fg-muted", |p| &mut p.muted),
    ("nx-fg-faint", |p| &mut p.faint),
    ("nx-icon", |p| &mut p.icon),
    ("nx-line", |p| &mut p.border),
    ("nx-primary", |p| &mut p.primary),
    ("nx-on-primary", |p| &mut p.primary_foreground),
    ("nx-ring", |p| &mut p.focus_ring),
];

/// `palette` with the theme's colours for its mode laid on; unchanged when the theme does not cover that mode.
pub fn paint(mut palette: Palette, theme: &ColourTheme) -> Palette {
    let Some(colours) = theme.mode(palette.dark) else {
        return palette;
    };
    for (token, field) in FIELDS {
        if let Some(colour) = colours.get(*token) {
            // Whole bytes, as the theme was stored, so a colour paints exactly as `gpui_kit::rgba` writes it.
            let byte = |channel: f64| (channel * 255.).round().clamp(0., 255.) as u32;
            let nexus_theme_rules::Rgba { r, g, b, a } = *colour;
            let hex = (byte(r) << 24) | (byte(g) << 16) | (byte(b) << 8) | byte(a);
            *field(&mut palette) = gpui_kit::rgba(hex).into();
        }
    }
    palette
}

#[cfg(not(any(test, feature = "test-support")))]
static ACTIVE: RwLock<Option<ColourTheme>> = RwLock::new(None);

// Per thread in tests, so one test's theme never paints another's palette.
#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static ACTIVE: std::cell::RefCell<Option<ColourTheme>> = const { std::cell::RefCell::new(None) };
}

#[cfg(not(any(test, feature = "test-support")))]
fn with_active<R>(change: impl FnOnce(&mut Option<ColourTheme>) -> R) -> R {
    change(&mut ACTIVE.write().unwrap_or_else(|poisoned| poisoned.into_inner()))
}

#[cfg(any(test, feature = "test-support"))]
fn with_active<R>(change: impl FnOnce(&mut Option<ColourTheme>) -> R) -> R {
    ACTIVE.with_borrow_mut(change)
}

/// Wear `theme` from now on (`None`: Nexus's look). True when that changed what the windows draw.
pub fn set_active(theme: Option<ColourTheme>) -> bool {
    with_active(|active| {
        if *active == theme {
            return false;
        }
        *active = theme;
        true
    })
}

/// Whether the worn theme has colours for this mode: its surfaces are then flat.
pub fn covers(dark: bool) -> bool {
    with_active(|active| active.as_ref().is_some_and(|theme| theme.mode(dark).is_some()))
}

/// `palette` in the worn theme's colours.
pub fn worn(palette: Palette) -> Palette {
    with_active(|active| active.as_ref().map_or(palette, |theme| paint(palette, theme)))
}

#[cfg(test)]
#[path = "colour_theme_tests.rs"]
mod tests;
