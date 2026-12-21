//! A theme's colours from untrusted JSON, checked as a whole: one wrong colour, unknown token or unreadable pair refuses
//! all of it, so an app never wears half a theme.
//!
//! [`parse`] is a catalog manifest's check (`{ light?, dark?, layout? }`, the first refusal) and the built-ins'. The
//! account form adds a version, a name and a description, and names every refusal at once: [`crate::account_theme`].

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::colour::{self, MIN_CONTRAST, Rgba};
use crate::layout::{self, Layout};
use crate::refusal::Refusal;
use crate::tokens::{Measure, Syntax, TokenSet};

/// One mode's colours, by token.
pub type Colours = BTreeMap<String, Rgba>;

/// A theme: a light mode, a dark mode or both, and an optional layout.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Theme {
    pub light: Option<Colours>,
    pub dark: Option<Colours>,
    pub layout: Option<Layout>,
}

impl Theme {
    /// The mode's colours, if the theme has that mode.
    pub fn mode(&self, dark: bool) -> Option<&Colours> {
        if dark { self.dark.as_ref() } else { self.light.as_ref() }
    }
}

/// One mode as the server stores it: each token to lower-case hex.
pub fn mode_json(colours: &Colours) -> Value {
    Value::Object(
        colours
            .iter()
            .map(|(token, colour)| (token.clone(), Value::from(colour::to_hex(*colour))))
            .collect(),
    )
}

/// `value`, a theme of `set` that [`parse`] accepts, as the server stores it. A colour of the hex syntax stays as it
/// was written, lower-cased, `ff` alpha included, so a stored manifest (and its content hash) does not change; a colour
/// of the account form's syntaxes becomes hex ([`mode_json`]). The layout is rebuilt from what came in.
pub fn stored_json(value: &Value, set: &TokenSet) -> Result<Value, Refusal> {
    let theme = parse(value, set)?;
    let object = value.as_object().ok_or_else(|| Refusal::new("not_object", ""))?;
    let mut out = Map::new();
    for (name, colours) in [("light", &theme.light), ("dark", &theme.dark)] {
        let Some(colours) = colours else { continue };
        let mode = match set.syntax {
            Syntax::Css => mode_json(colours),
            Syntax::Hex => Value::Object(
                object[name]
                    .as_object()
                    .map(|written| {
                        written
                            .iter()
                            .filter_map(|(token, text)| {
                                Some((token.clone(), Value::from(text.as_str()?.to_ascii_lowercase())))
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            ),
        };
        out.insert(name.into(), mode);
    }
    if let Some(layout) = &theme.layout {
        out.insert("layout".into(), layout::to_json(layout));
    }
    Ok(Value::Object(out))
}

/// `value` as a theme of `set`, or the first reason it is not one. A mode or layout written as `null` is refused, as
/// the server refuses it.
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
            None => None,
            Some(raw) => Some(layout::parse(raw).map_err(|refusal| refusal.under("layout"))?),
        },
        None => None,
    };
    Ok(Theme { light, dark, layout })
}

fn read_mode(object: &Map<String, Value>, name: &str, dark: bool, set: &TokenSet) -> Result<Option<Colours>, Refusal> {
    let Some(raw) = object.get(name) else {
        return Ok(None);
    };
    let (colours, mut refusals) = read_colours(raw, set);
    if refusals.is_empty() {
        refusals = contrast_refusals(&colours, dark, set);
    }
    match refusals.into_iter().next() {
        Some(refusal) => Err(refusal.under(name)),
        None => Ok(Some(colours)),
    }
}

fn in_a_pair(set: &TokenSet, token: &str) -> bool {
    set.pairs
        .iter()
        .any(|(text, surface)| *text == token || *surface == token)
}

/// One mode's colours: known tokens and colours of the set's syntax only. Every refusal is named, in the mode's key
/// order; `not_object` when the mode is not an object, and `empty_mode` when it sets no token.
pub(crate) fn read_colours(value: &Value, set: &TokenSet) -> (Colours, Vec<Refusal>) {
    let mut colours = Colours::new();
    let Some(object) = value.as_object() else {
        return (colours, vec![Refusal::new("not_object", "")]);
    };
    if object.is_empty() {
        return (colours, vec![Refusal::new("empty_mode", "")]);
    }
    let mut refusals = Vec::new();
    for (token, text) in object {
        if !set.tokens.contains(&token.as_str()) {
            refusals.push(Refusal::new("unknown_token", token.clone()));
            continue;
        }
        let Some(text) = text.as_str() else {
            refusals.push(Refusal::new("bad_colour", token.clone()));
            continue;
        };
        let colour = match set.syntax {
            Syntax::Hex => colour::parse(text),
            Syntax::Css => colour::parse_css(text),
        };
        let Some(colour) = colour else {
            refusals.push(Refusal::new("bad_colour", token.clone()));
            continue;
        };
        // A text colour, or a surface text sits on, is written `#rrggbb`: no alpha pair, not even `ff`.
        if set.opaque_pairs && text.len() != 7 && in_a_pair(set, token) {
            refusals.push(Refusal::new("translucent_text", token.clone()));
            continue;
        }
        colours.insert(token.clone(), colour);
    }
    (colours, refusals)
}

/// Each pair of text and surface below [`MIN_CONTRAST`], in the set's pair order. A token the mode leaves out has
/// Nexus's own value.
pub(crate) fn contrast_refusals(colours: &Colours, dark: bool, set: &TokenSet) -> Vec<Refusal> {
    let value = |token: &str| {
        colours
            .get(token)
            .copied()
            .unwrap_or_else(|| Rgba::rgb(set.default(dark, token)))
    };
    set.pairs
        .iter()
        .filter_map(|(text, surface)| {
            let ratio = match set.measure {
                Measure::WhenSet => {
                    if !colours.contains_key(*text) && !colours.contains_key(*surface) {
                        return None;
                    }
                    colour::contrast(value(text), value(surface))
                }
                Measure::OverWhite => colour::contrast_over_white(value(text), value(surface)),
            };
            let places = set.ratio_decimals;
            (ratio < MIN_CONTRAST)
                .then(|| Refusal::new("low_contrast", format!("{text} on {surface} ({ratio:.places$}:1)")))
        })
        .collect()
}
