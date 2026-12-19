//! A theme from untrusted JSON, checked as a whole: one wrong colour, unknown token or unreadable pair refuses all of
//! it, so an app never wears half a theme.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::colour::{self, MIN_CONTRAST, Rgba};
use crate::layout::{self, Layout};
use crate::refusal::Refusal;
use crate::tokens::TokenSet;

/// One mode's colours, by token.
pub type Colours = BTreeMap<String, Rgba>;

/// A theme: a light mode, a dark mode or both, and in a catalog manifest an optional layout.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Theme {
    pub light: Option<Colours>,
    pub dark: Option<Colours>,
    /// Read only where the set names `layout` ([`crate::tokens::CATALOG`]); the account's layout is read on its own
    /// ([`crate::layout::from_account`]), so a wrong layout never takes the colours away.
    pub layout: Option<Layout>,
}

impl Theme {
    /// The mode's colours, if the theme has that mode.
    pub fn mode(&self, dark: bool) -> Option<&Colours> {
        if dark { self.dark.as_ref() } else { self.light.as_ref() }
    }
}

/// `value` as a theme of `set`, or why not.
pub fn parse(value: &Value, set: &TokenSet) -> Result<Theme, Refusal> {
    let object = value.as_object().ok_or_else(|| Refusal::new("not_object", ""))?;
    if let Some(allowed) = set.top_level
        && let Some(extra) = object.keys().find(|key| !allowed.contains(&key.as_str()))
    {
        return Err(Refusal::new("unknown_field", extra.clone()));
    }
    let light = read_mode(object, "light", false, set)?;
    let dark = read_mode(object, "dark", true, set)?;
    if light.is_none() && dark.is_none() {
        return Err(Refusal::new("no_mode", ""));
    }
    let layout = match set.top_level {
        Some(_) => match object.get("layout") {
            None | Some(Value::Null) => None,
            Some(raw) => Some(layout::parse(raw).map_err(|refusal| refusal.under("layout"))?),
        },
        None => None,
    };
    Ok(Theme { light, dark, layout })
}

fn read_mode(object: &Map<String, Value>, name: &str, dark: bool, set: &TokenSet) -> Result<Option<Colours>, Refusal> {
    match object.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(raw) => mode(raw, dark, set).map(Some).map_err(|refusal| refusal.under(name)),
    }
}

fn in_a_pair(set: &TokenSet, token: &str) -> bool {
    set.pairs
        .iter()
        .any(|(text, surface)| *text == token || *surface == token)
}

/// One mode: known tokens and colours only, and every pair of text and surface readable.
fn mode(value: &Value, dark: bool, set: &TokenSet) -> Result<Colours, Refusal> {
    let object = value.as_object().ok_or_else(|| Refusal::new("not_object", ""))?;
    let mut colours = Colours::new();
    for (token, text) in object {
        if !set.tokens.contains(&token.as_str()) {
            return Err(Refusal::new("unknown_token", token.clone()));
        }
        let colour = text
            .as_str()
            .and_then(colour::parse)
            .ok_or_else(|| Refusal::new("bad_colour", token.clone()))?;
        if set.opaque_pairs && !colour.is_opaque() && in_a_pair(set, token) {
            return Err(Refusal::new("translucent_text", token.clone()));
        }
        colours.insert(token.clone(), colour);
    }
    if colours.is_empty() {
        return Err(Refusal::new("empty_mode", ""));
    }
    let base = Rgba::rgb(set.default(dark, set.base));
    let resolved = |token: &str| {
        let colour = colours
            .get(token)
            .copied()
            .unwrap_or_else(|| Rgba::rgb(set.default(dark, token)));
        colour::over(colour, base)
    };
    for (text, surface) in set.pairs {
        let ratio = colour::contrast(resolved(text), resolved(surface));
        if ratio < MIN_CONTRAST {
            return Err(Refusal::new(
                "low_contrast",
                format!("{text} on {surface} ({ratio:.2}:1)"),
            ));
        }
    }
    Ok(colours)
}
