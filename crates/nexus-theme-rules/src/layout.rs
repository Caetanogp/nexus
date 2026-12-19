//! How a theme may arrange the desktop workspace: which Workbench tool opens on start and how wide, the order of the
//! Workbench's tools, and the order of the sidebar's places.
//!
//! A layout names items by stable ids ([`TOOLS`], [`PLACES`]). A list orders them; an item it leaves out is hidden.
//! Only an item another way still opens may be hidden ([`HIDEABLE_TOOLS`], [`HIDEABLE_PLACES`]), so hiding never takes
//! a feature away: the essentials are never in a hideable list. Anything unknown, repeated or unsafe refuses the whole
//! layout. The browser may open at a web page, `https` only and without credentials.

use serde_json::{Map, Value};

use crate::refusal::Refusal;

/// The Workbench's tools and the side chat, in Nexus's own order.
pub const TOOLS: &[&str] = &[
    "changes",
    "files",
    "browser",
    "terminal",
    "artifacts",
    "agents",
    "side-chat",
];

/// The tools a layout may hide: each has a palette row that opens it.
pub const HIDEABLE_TOOLS: &[&str] = &["changes", "files", "browser", "terminal"];

/// The tools a layout may open on start: every tool but the side chat, which needs a session.
pub const FOCUS_TOOLS: &[&str] = &["changes", "files", "browser", "terminal", "artifacts", "agents"];

/// The sidebar's places, in Nexus's own order.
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
    /// For the browser: an `https` page.
    pub url: Option<String>,
}

/// A theme's arrangement of the workspace. A part it leaves out keeps Nexus's own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layout {
    pub focus: Option<Focus>,
    /// The Workbench's tools, in order. Left out: hidden.
    pub tools: Option<Vec<String>>,
    /// The sidebar's places, in order. Left out: hidden.
    pub places: Option<Vec<String>>,
}

/// An object with only `allowed` keys.
fn object<'a>(value: &'a Value, allowed: &[&str]) -> Result<&'a Map<String, Value>, Refusal> {
    let object = value.as_object().ok_or_else(|| Refusal::new("not_object", ""))?;
    match object.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(extra) => Err(Refusal::new("unknown_field", extra.clone())),
        None => Ok(object),
    }
}

/// A list of ids from `known`, each once, holding every id that may not be hidden.
fn order(value: &Value, known: &[&str], hideable: &[&str]) -> Result<Vec<String>, Refusal> {
    let ids: Vec<String> = value
        .as_array()
        .and_then(|list| list.iter().map(|id| id.as_str().map(str::to_string)).collect())
        .ok_or_else(|| Refusal::new("bad_list", ""))?;
    let mut seen: Vec<&str> = Vec::new();
    for id in &ids {
        if !known.contains(&id.as_str()) {
            return Err(Refusal::new("unknown_id", id.clone()));
        }
        if seen.contains(&id.as_str()) {
            return Err(Refusal::new("duplicate_id", id.clone()));
        }
        seen.push(id);
    }
    match known.iter().find(|id| !hideable.contains(id) && !seen.contains(id)) {
        Some(essential) => Err(Refusal::new("essential_hidden", *essential)),
        None => Ok(ids),
    }
}

/// The lower-case host of an `https` address with a host and no credentials, as the browser may open it.
pub fn https_domain(address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    url.host_str().map(str::to_ascii_lowercase)
}

fn focus(value: &Value) -> Result<Focus, Refusal> {
    let object = object(value, &["tool", "width", "openOnStart", "url"])?;
    let tool = object
        .get("tool")
        .and_then(Value::as_str)
        .filter(|tool| FOCUS_TOOLS.contains(tool))
        .ok_or_else(|| Refusal::new("bad_focus_tool", "tool"))?;
    let width = match object.get("width") {
        None => None,
        Some(width) => Some(
            width
                .as_f64()
                .map(|width| width as f32)
                .filter(|width| (WIDTH_MIN..=WIDTH_MAX).contains(width))
                .ok_or_else(|| Refusal::new("bad_width", "width"))?,
        ),
    };
    let open_on_start = match object.get("openOnStart") {
        None => true,
        Some(open) => open
            .as_bool()
            .ok_or_else(|| Refusal::new("bad_open_on_start", "openOnStart"))?,
    };
    let url = match object.get("url") {
        None => None,
        // Only the browser opens a page, and only an https one.
        Some(_) if tool != "browser" => return Err(Refusal::new("url_not_browser", "url")),
        Some(url) => Some(
            url.as_str()
                .filter(|url| https_domain(url).is_some())
                .ok_or_else(|| Refusal::new("bad_url", "url"))?
                .to_string(),
        ),
    };
    Ok(Focus {
        tool: tool.to_string(),
        width,
        open_on_start,
        url,
    })
}

/// A layout from untrusted JSON (`{ focus?, sidePane?: { tabs }, sidebar? }`), or why not.
pub fn parse(value: &Value) -> Result<Layout, Refusal> {
    let object = object(value, &["focus", "sidePane", "sidebar"])?;
    let focus = match object.get("focus") {
        None => None,
        Some(raw) => Some(focus(raw).map_err(|refusal| refusal.under("focus"))?),
    };
    let tools = match object.get("sidePane") {
        None => None,
        Some(raw) => Some(tabs(raw).map_err(|refusal| refusal.under("sidePane"))?),
    };
    let places = match object.get("sidebar") {
        None => None,
        Some(raw) => Some(order(raw, PLACES, HIDEABLE_PLACES).map_err(|refusal| refusal.under("sidebar"))?),
    };
    // A focused tool the layout hides could not open.
    if let (Some(focus), Some(tools)) = (&focus, &tools)
        && !tools.contains(&focus.tool)
    {
        return Err(Refusal::new("focus_hidden", focus.tool.clone()));
    }
    Ok(Layout { focus, tools, places })
}

fn tabs(value: &Value) -> Result<Vec<String>, Refusal> {
    let tabs = object(value, &["tabs"])?
        .get("tabs")
        .ok_or_else(|| Refusal::new("bad_list", "tabs"))?;
    order(tabs, TOOLS, HIDEABLE_TOOLS).map_err(|refusal| refusal.under("tabs"))
}

/// The layout of the imported theme the account's answer (`{ selected, imported }`) puts on. `None` when that theme
/// has no layout (built-in themes never do).
pub fn from_account(answer: &Value) -> Option<Result<Layout, Refusal>> {
    let selected = answer.get("selected")?.as_str()?;
    let entry = answer
        .get("imported")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(selected))?;
    Some(parse(entry.get("theme")?.get("layout")?))
}

/// `items` (ids, in Nexus's order) as `order` arranges them: in its order, without the ones it leaves out. With no
/// order, as they are. An item the order names but `items` lacks (one this screen can't open) is skipped.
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
