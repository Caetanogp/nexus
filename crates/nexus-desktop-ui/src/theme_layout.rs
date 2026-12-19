//! How a theme arranges the workspace: which Workbench tool opens on start and how wide, the order of the
//! Workbench's tools, and the order of the sidebar's places.
//!
//! A layout names items by stable ids ([`TOOLS`], [`PLACES`]). A list orders them; an item it leaves out is hidden.
//! Only an item the palette also opens may be hidden ([`HIDEABLE_TOOLS`], [`HIDEABLE_PLACES`]), so hiding never takes
//! a feature away: the essentials (New session, Search, Inbox, More and the Assistant in the sidebar, the main area
//! and its composer, Settings) are never in a hideable list. Anything unknown, repeated or unsafe refuses the whole
//! layout, and Nexus's own arrangement stays.
//!
//! The browser may open at a web page, `https` only. The app opens it only once the person opened that domain from the
//! palette (`theme_prefs.rs` keeps the domains).
//!
//! Off unless `NEXUS_DESKTOP_THEMES=1` (`colour_theme::enabled`), and while the person keeps the theme's layout on.
//!
//! The rules (ids, what may be hidden, the focus, the page) are `nexus_theme_rules::layout`'s, the same every app
//! follows. This module keeps the layout in use and the focus that opens once per launch.

use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

pub use nexus_theme_rules::layout::{
    Focus, HIDEABLE_PLACES, HIDEABLE_TOOLS, Layout as ThemeLayout, PLACES, TOOLS, WIDTH_MAX, WIDTH_MIN, arrange,
    https_domain,
};

/// A layout from untrusted JSON (`{ focus?, sidePane?: { tabs }, sidebar? }`), or `None` when any part of it is not
/// one the app takes.
pub fn parse(value: &Value) -> Option<ThemeLayout> {
    nexus_theme_rules::layout::parse(value).ok()
}

/// The layout of the theme the account's answer (`{ selected, imported }`) puts on: its `layout`, when it has one the
/// app takes. Nexus's built-in themes have none.
pub fn from_account(answer: &Value) -> Option<ThemeLayout> {
    nexus_theme_rules::layout::from_account(answer)?.ok()
}

static ACTIVE: RwLock<Option<ThemeLayout>> = RwLock::new(None);
/// Whether the focus has opened in this launch: once, so a later read of the account does not take the person's
/// Workbench back.
static FOCUSED: AtomicBool = AtomicBool::new(false);

/// Arrange the workspace as `layout` says from now on (`None`: Nexus's own). True when that changed it.
pub fn set_active(layout: Option<ThemeLayout>) -> bool {
    let mut active = ACTIVE.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    if *active == layout {
        return false;
    }
    *active = layout;
    true
}

/// The layout in use, if any.
pub fn active() -> Option<ThemeLayout> {
    ACTIVE.read().ok().and_then(|active| active.clone())
}

/// The focus to open now: the first call in this launch that has one, when it opens on start.
pub fn take_focus() -> Option<Focus> {
    let focus = active()?.focus.filter(|focus| focus.opens_on_start())?;
    (!FOCUSED.swap(true, Ordering::Relaxed)).then_some(focus)
}

#[cfg(test)]
#[path = "theme_layout_tests.rs"]
mod tests;
