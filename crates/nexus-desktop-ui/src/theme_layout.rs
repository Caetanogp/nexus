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

use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Map, Value};

/// The Workbench's tools and the side chat, in Nexus's own order (`side_pane.rs`'s `Tool::ALL`, then Side chat).
pub const TOOLS: &[&str] = &[
    "changes",
    "files",
    "browser",
    "terminal",
    "artifacts",
    "agents",
    "side-chat",
];

/// The tools a layout may hide: each has a palette row that opens it (`search.rs`'s Workbench group).
pub const HIDEABLE_TOOLS: &[&str] = &["changes", "files", "browser", "terminal"];

/// The tools a layout may open on start: every tool but the side chat, which needs a session.
const FOCUS_TOOLS: &[&str] = &["changes", "files", "browser", "terminal", "artifacts", "agents"];

/// The sidebar's places, in Nexus's own order (`sidebar.rs`).
pub const PLACES: &[&str] = &["assistant", "new-session", "search", "inbox", "artifacts", "more"];

/// The places a layout may hide: Artifacts, which the palette's Artifacts page opens.
pub const HIDEABLE_PLACES: &[&str] = &["artifacts"];

/// The narrowest and widest share of the window the focused tool may take, so the main area always keeps room.
pub const WIDTH_MIN: f32 = 0.3;
pub const WIDTH_MAX: f32 = 0.7;

/// The tool the theme opens on start.
#[derive(Debug, Clone, PartialEq)]
pub struct Focus {
    /// One of [`FOCUS_TOOLS`].
    pub tool: String,
    /// Its share of the window's width, from [`WIDTH_MIN`] to [`WIDTH_MAX`].
    pub width: Option<f32>,
    pub open_on_start: bool,
    /// For the browser: an `https` page, opened once the person allowed its domain.
    pub url: Option<String>,
}

/// A theme's arrangement of the workspace. A part it leaves out keeps Nexus's own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ThemeLayout {
    pub focus: Option<Focus>,
    /// The Workbench's tools, in order. Left out: hidden.
    pub tools: Option<Vec<String>>,
    /// The sidebar's places, in order. Left out: hidden.
    pub places: Option<Vec<String>>,
}

/// An object with only `allowed` keys.
fn object<'a>(value: &'a Value, allowed: &[&str]) -> Option<&'a Map<String, Value>> {
    let object = value.as_object()?;
    object
        .keys()
        .all(|key| allowed.contains(&key.as_str()))
        .then_some(object)
}

/// A list of ids from `known`, each once, holding every id that may not be hidden.
fn order(value: &Value, known: &[&str], hideable: &[&str]) -> Option<Vec<String>> {
    let ids: Vec<String> = value
        .as_array()?
        .iter()
        .map(|id| id.as_str().map(str::to_string))
        .collect::<Option<_>>()?;
    let mut seen: Vec<&str> = Vec::new();
    for id in &ids {
        if !known.contains(&id.as_str()) || seen.contains(&id.as_str()) {
            return None;
        }
        seen.push(id);
    }
    known
        .iter()
        .all(|id| hideable.contains(id) || seen.contains(id))
        .then_some(ids)
}

/// An `https` address with a host and no credentials, as the browser may open it.
pub fn https_domain(address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    url.host_str().map(str::to_ascii_lowercase)
}

fn focus(value: &Value) -> Option<Focus> {
    let object = object(value, &["tool", "width", "openOnStart", "url"])?;
    let tool = object.get("tool")?.as_str()?;
    if !FOCUS_TOOLS.contains(&tool) {
        return None;
    }
    let width = match object.get("width") {
        None => None,
        Some(width) => Some(
            width
                .as_f64()
                .map(|width| width as f32)
                .filter(|width| (WIDTH_MIN..=WIDTH_MAX).contains(width))?,
        ),
    };
    let open_on_start = match object.get("openOnStart") {
        None => true,
        Some(open) => open.as_bool()?,
    };
    let url = match object.get("url") {
        None => None,
        // Only the browser opens a page, and only an https one.
        Some(url) => Some(
            url.as_str()
                .filter(|url| tool == "browser" && https_domain(url).is_some())?
                .to_string(),
        ),
    };
    Some(Focus {
        tool: tool.to_string(),
        width,
        open_on_start,
        url,
    })
}

/// A layout from untrusted JSON (`{ focus?, sidePane?: { tabs }, sidebar? }`), or `None` when any part of it is not
/// one the app takes.
pub fn parse(value: &Value) -> Option<ThemeLayout> {
    let object = object(value, &["focus", "sidePane", "sidebar"])?;
    let focus = match object.get("focus") {
        None => None,
        Some(raw) => Some(focus(raw)?),
    };
    let tools = match object.get("sidePane") {
        None => None,
        Some(raw) => Some(order(object_tabs(raw)?, TOOLS, HIDEABLE_TOOLS)?),
    };
    let places = match object.get("sidebar") {
        None => None,
        Some(raw) => Some(order(raw, PLACES, HIDEABLE_PLACES)?),
    };
    // A focused tool the layout hides could not open.
    if let (Some(focus), Some(tools)) = (&focus, &tools)
        && !tools.contains(&focus.tool)
    {
        return None;
    }
    Some(ThemeLayout { focus, tools, places })
}

fn object_tabs(value: &Value) -> Option<&Value> {
    object(value, &["tabs"])?.get("tabs")
}

/// The layout of the theme the account's answer (`{ selected, imported }`) puts on: its `layout`, when it has one the
/// app takes. Nexus's built-in themes have none.
pub fn from_account(answer: &Value) -> Option<ThemeLayout> {
    let selected = answer.get("selected")?.as_str()?;
    let entry = answer
        .get("imported")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(selected))?;
    parse(entry.get("theme")?.get("layout")?)
}

/// `items` (ids, in Nexus's order) as `order` arranges them: in its order, without the ones it leaves out. With no
/// order, as they are. An item the order names but `items` lacks (a tool this screen can't open) is skipped.
pub fn arrange<'a>(items: impl IntoIterator<Item = &'a str>, order: Option<&[String]>) -> Vec<&'a str> {
    let items: Vec<&str> = items.into_iter().collect();
    match order {
        None => items,
        Some(order) => order
            .iter()
            .filter_map(|id| items.iter().find(|item| **item == id.as_str()).copied())
            .collect(),
    }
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
    let focus = active()?.focus.filter(|focus| focus.open_on_start)?;
    (!FOCUSED.swap(true, Ordering::Relaxed)).then_some(focus)
}

#[cfg(test)]
#[path = "theme_layout_tests.rs"]
mod tests;
