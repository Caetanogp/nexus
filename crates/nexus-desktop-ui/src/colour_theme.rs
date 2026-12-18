//! The person's colour theme: the one on their account (`GET /v1/theme`), the same copy web wears.
//!
//! A theme is colours only: per mode, web's brand v5 token names to
//! `#rrggbb` or `#rrggbbaa`. Gateway and web check a theme before they keep it; the app checks every colour again, as
//! web does with the account's copy, and refuses the whole theme on any doubt, so Nexus's own colours stay.
//! A mode the theme leaves out keeps Nexus's look. While a theme covers a mode, its surfaces are flat: Transparency
//! does not apply, as web turns Frost off under a theme.
//!
//! Off unless `NEXUS_DESKTOP_THEMES=1` ([`enabled`]).

use std::collections::BTreeMap;
#[cfg(not(any(test, feature = "test-support")))]
use std::sync::RwLock;

use gpui_kit::{Hsla, Rgba};
use serde_json::Value;

use crate::palette::Palette;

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

/// The id of Nexus's own look: no theme.
pub const NEXUS: &str = "nexus";

/// The tokens a theme may set: web's `THEME_TOKENS`.
const TOKENS: &[&str] = &[
    "background",
    "foreground",
    "card",
    "card-foreground",
    "popover",
    "popover-foreground",
    "primary",
    "primary-foreground",
    "secondary",
    "secondary-foreground",
    "muted",
    "muted-foreground",
    "accent",
    "accent-foreground",
    "border",
    "input",
    "ring",
    "selection-background",
    "selection-foreground",
    "nx-frame",
    "nx-bg",
    "nx-bg-subtle",
    "nx-bg-sunken",
    "nx-bg-raised",
    "nx-code-well",
    "nx-terminal",
    "nx-terminal-text",
    "nx-fill",
    "nx-fill-strong",
    "nx-hover",
    "nx-control-fill",
    "nx-control-on",
    "nx-edge",
    "nx-edge-strong",
    "nx-line",
    "nx-line-strong",
    "nx-fg",
    "nx-fg-strong",
    "nx-fg-soft",
    "nx-fg-muted",
    "nx-fg-faint",
    "nx-icon",
    "nx-primary",
    "nx-on-primary",
    "nx-ring",
];

/// Text over the surface it sits on: each pair needs 4.5:1 (web's `CONTRAST_PAIRS`).
const PAIRS: &[(&str, &str)] = &[
    ("foreground", "background"),
    ("nx-fg", "nx-bg"),
    ("nx-fg", "nx-bg-subtle"),
    ("card-foreground", "card"),
    ("popover-foreground", "popover"),
    ("nx-fg-muted", "nx-bg"),
    ("nx-on-primary", "nx-primary"),
    ("primary-foreground", "primary"),
];

/// The least contrast text needs (WCAG 2.2 AA, normal text).
const MIN_CONTRAST: f32 = 4.5;

/// Nexus's own value of each token in a pair (web's `DEFAULT_COLOURS`), for a theme that sets only one side.
fn nexus_default(dark: bool, token: &str) -> u32 {
    let (light, dark_value) = match token {
        "foreground" | "card-foreground" | "popover-foreground" | "nx-fg" => (0x1c1c1e, 0xececec),
        "background" | "nx-bg" => (0xfbfbfc, 0x18181a),
        "card" | "popover" => (0xffffff, 0x212123),
        "nx-bg-subtle" => (0xf2f2f4, 0x1c1c1e),
        "nx-fg-muted" => (0x5c5c60, 0xa1a1a6),
        "primary" | "nx-primary" => (0x000000, 0xffffff),
        "primary-foreground" | "nx-on-primary" => (0xfbfbfc, 0x18181a),
        _ => (0x000000, 0x000000),
    };
    if dark { dark_value } else { light }
}

/// One mode's colours, by token, each checked.
pub type Colours = BTreeMap<String, Rgba>;

/// A theme the app can wear: a light mode, a dark mode or both.
#[derive(Debug, Clone, PartialEq)]
pub struct ColourTheme {
    pub light: Option<Colours>,
    pub dark: Option<Colours>,
}

impl ColourTheme {
    fn mode(&self, dark: bool) -> Option<&Colours> {
        if dark { self.dark.as_ref() } else { self.light.as_ref() }
    }
}

/// `#rrggbb` or `#rrggbbaa`, in any case.
fn colour(text: &str) -> Option<Rgba> {
    let hex = text.strip_prefix('#')?;
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(gpui_kit::rgb(value)),
        8 => Some(gpui_kit::rgba(value)),
        _ => None,
    }
}

/// A colour with its alpha laid over `base`, opaque.
fn over(top: Rgba, base: Rgba) -> Rgba {
    let mix = |a: f32, b: f32| a * top.a + b * (1. - top.a);
    Rgba {
        r: mix(top.r, base.r),
        g: mix(top.g, base.g),
        b: mix(top.b, base.b),
        a: 1.,
    }
}

fn luminance(colour: Rgba) -> f32 {
    let channel = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(colour.r) + 0.7152 * channel(colour.g) + 0.0722 * channel(colour.b)
}

/// WCAG contrast between two opaque colours.
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// One mode from untrusted JSON: known tokens and colours only, and every text pair readable.
fn mode(value: &Value, dark: bool) -> Option<Colours> {
    let colours: Colours = value
        .as_object()?
        .iter()
        .map(|(token, text)| {
            let known = TOKENS.contains(&token.as_str());
            known
                .then(|| colour(text.as_str()?))
                .flatten()
                .map(|colour| (token.clone(), colour))
        })
        .collect::<Option<_>>()?;
    if colours.is_empty() {
        return None;
    }
    let base = gpui_kit::rgb(nexus_default(dark, "nx-bg"));
    let resolved = |token: &str| {
        let colour = colours
            .get(token)
            .copied()
            .unwrap_or_else(|| gpui_kit::rgb(nexus_default(dark, token)));
        over(colour, base)
    };
    PAIRS
        .iter()
        .all(|(text, surface)| contrast(resolved(text), resolved(surface)) >= MIN_CONTRAST)
        .then_some(colours)
}

/// A theme from untrusted JSON (`{ light?, dark? }`), or `None` when any part of it is not a readable theme.
pub fn parse(value: &Value) -> Option<ColourTheme> {
    let object = value.as_object()?;
    let read = |key: &str, dark: bool| match object.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(raw) => mode(raw, dark).map(Some),
    };
    let theme = ColourTheme {
        light: read("light", false)?,
        dark: read("dark", true)?,
    };
    (theme.light.is_some() || theme.dark.is_some()).then_some(theme)
}

/// The theme the account's answer (`{ selected, imported }`) puts on: a built-in or one of the imported, or `None` for
/// Nexus's look, an unknown id, or a theme that does not check out.
pub fn from_account(answer: &Value) -> Option<ColourTheme> {
    crate::colour_theme_account::Account::read(answer)?.worn()
}

/// Web's id for an imported theme: `custom-` and 1 to 48 of `a-z`, `0-9` and `-`.
pub(crate) fn is_custom_id(id: &str) -> bool {
    id.strip_prefix("custom-").is_some_and(|rest| {
        (1..=48).contains(&rest.len())
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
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
            *field(&mut palette) = (*colour).into();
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
