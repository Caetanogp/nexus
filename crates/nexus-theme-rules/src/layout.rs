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
pub const WIDTH_MIN: f64 = 0.3;
pub const WIDTH_MAX: f64 = 0.7;

/// The tool the theme opens on start. Each field is what the layout wrote, so [`to_json`] gives back the same JSON.
#[derive(Debug, Clone, PartialEq)]
pub struct Focus {
    /// One of [`FOCUS_TOOLS`].
    pub tool: String,
    /// Its share of the window's width, from [`WIDTH_MIN`] to [`WIDTH_MAX`].
    pub width: Option<f64>,
    /// `openOnStart` as written; [`Focus::opens_on_start`] reads it.
    pub open_on_start: Option<bool>,
    /// For the browser: an `https` page.
    pub url: Option<String>,
}

impl Focus {
    /// Whether the tool opens on start: yes unless the layout says `"openOnStart": false`.
    pub fn opens_on_start(&self) -> bool {
        self.open_on_start.unwrap_or(true)
    }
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

/// A list of ids from `known`, each once, holding every id that may not be hidden. Each element is checked in turn,
/// as the server does (a string, then a known id, then once), so mixed bad input names the same first refusal.
fn order(value: &Value, known: &[&str], hideable: &[&str]) -> Result<Vec<String>, Refusal> {
    let list = value.as_array().ok_or_else(|| Refusal::new("bad_list", ""))?;
    let mut ids: Vec<String> = Vec::new();
    for id in list {
        let id = id.as_str().ok_or_else(|| Refusal::new("bad_list", ""))?;
        if !known.contains(&id) {
            return Err(Refusal::new("unknown_id", id));
        }
        if ids.iter().any(|seen| seen == id) {
            return Err(Refusal::new("duplicate_id", id));
        }
        ids.push(id.to_string());
    }
    match known
        .iter()
        .find(|id| !hideable.contains(id) && !ids.iter().any(|seen| seen == *id))
    {
        Some(essential) => Err(Refusal::new("essential_hidden", *essential)),
        None => Ok(ids),
    }
}

/// The lower-case host of an `https` address with a host and no credentials, as the browser may open it.
///
/// Only the plain form is read: `https://`, an ASCII host name (letters, digits, `-`, `_`, dots) or a dotted IPv4
/// address, an optional port, then nothing or a path, query or fragment. Anything a browser would rewrite first
/// (backslashes, `@`, percent escapes, `xn--` names, numeric hosts other than four bytes) is refused, so the host
/// read here is the one the browser opens.
pub fn https_domain(address: &str) -> Option<String> {
    let address = address.trim_matches(|c: char| c <= ' ');
    let (scheme, rest) = address.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let host = match authority.rsplit_once(':') {
        Some((host, port))
            if port.bytes().all(|b| b.is_ascii_digit()) && (port.is_empty() || port.parse::<u16>().is_ok()) =>
        {
            host
        }
        Some(_) => return None,
        None => authority,
    };
    let name = host.strip_suffix('.').unwrap_or(host);
    let labels: Vec<&str> = name.split('.').collect();
    let label_ok = |label: &&str| {
        !label.is_empty()
            && !label.get(..4).is_some_and(|start| start.eq_ignore_ascii_case("xn--"))
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    if !labels.iter().all(label_ok) {
        return None;
    }
    // A host ending in a number is an IPv4 address to a browser: only the plain four-byte form is read.
    let last = labels[labels.len() - 1];
    let numeric = last.bytes().all(|b| b.is_ascii_digit())
        || (last.get(..2).is_some_and(|start| start.eq_ignore_ascii_case("0x"))
            && last[2..].bytes().all(|b| b.is_ascii_hexdigit()));
    let byte = |label: &&str| label.parse::<u8>().is_ok() && (*label == "0" || !label.starts_with('0'));
    if numeric && (labels.len() != 4 || name != host || !labels.iter().all(byte)) {
        return None;
    }
    Some(host.to_ascii_lowercase())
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
                .filter(|width| (WIDTH_MIN..=WIDTH_MAX).contains(width))
                .ok_or_else(|| Refusal::new("bad_width", "width"))?,
        ),
    };
    let open_on_start = match object.get("openOnStart") {
        None => None,
        Some(open) => Some(
            open.as_bool()
                .ok_or_else(|| Refusal::new("bad_open_on_start", "openOnStart"))?,
        ),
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

/// The layout as the server stores it, rebuilt from the parsed values: only the parts and fields it was given, in the
/// order `focus` (`tool`, `width`, `openOnStart`, `url`), `sidePane`, `sidebar`. A layout read back and written again
/// is the same JSON.
pub fn to_json(layout: &Layout) -> Value {
    let mut out = Map::new();
    if let Some(focus) = &layout.focus {
        let mut part = Map::new();
        part.insert("tool".into(), Value::from(focus.tool.clone()));
        if let Some(width) = focus.width {
            part.insert("width".into(), Value::from(width));
        }
        if let Some(open) = focus.open_on_start {
            part.insert("openOnStart".into(), Value::from(open));
        }
        if let Some(url) = &focus.url {
            part.insert("url".into(), Value::from(url.clone()));
        }
        out.insert("focus".into(), Value::Object(part));
    }
    if let Some(tools) = &layout.tools {
        let mut pane = Map::new();
        pane.insert("tabs".into(), Value::from(tools.clone()));
        out.insert("sidePane".into(), Value::Object(pane));
    }
    if let Some(places) = &layout.places {
        out.insert("sidebar".into(), Value::from(places.clone()));
    }
    Value::Object(out)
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
