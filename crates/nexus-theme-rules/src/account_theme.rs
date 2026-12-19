//! A theme as the account keeps it, the form `PUT /v1/theme` stores for each imported theme:
//! `{ version: 1, name, description?, light?, dark?, layout? }`, in the web app's token names. Every refusal is named
//! at once, as the server names them, and a theme that passes comes back in the one form the server stores
//! ([`to_json`]): lower-case hex colours, a trimmed name and description, the layout rebuilt.

use serde_json::{Map, Value};
use unicode_properties::general_category::{GeneralCategoryGroup, UnicodeGeneralCategory};

use crate::layout;
use crate::refusal::Refusal;
use crate::theme::{self, Colours, Theme};
use crate::tokens::ACCOUNT;

/// The keys a theme may hold.
pub const KEYS: &[&str] = &["version", "name", "description", "light", "dark", "layout"];
/// The longest name, in characters.
pub const NAME_MAX: usize = 40;
/// The longest description, in characters.
pub const DESCRIPTION_MAX: usize = 120;

/// A theme that passed, as the server keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub name: String,
    pub description: Option<String>,
    pub theme: Theme,
}

/// A name: 1 to [`NAME_MAX`] letters, numbers, spaces or `. _ ' -`, starting with a letter or a number.
pub fn name_ok(name: &str) -> bool {
    let word = |c: char| {
        matches!(
            c.general_category_group(),
            GeneralCategoryGroup::Letter | GeneralCategoryGroup::Number
        )
    };
    let mut chars = name.chars();
    name.chars().count() <= NAME_MAX
        && chars.next().is_some_and(word)
        && chars.all(|c| word(c) || matches!(c, ' ' | '.' | '_' | '\'' | '-'))
}

/// A description: plain text of at most [`DESCRIPTION_MAX`] characters, no control characters and no `<` or `>`.
fn description_ok(text: &str) -> bool {
    text.chars().count() <= DESCRIPTION_MAX && !text.chars().any(|c| c < ' ' || c == '<' || c == '>')
}

/// A mode's colours, or `None` with its refusals added.
fn read_mode(object: &Map<String, Value>, name: &str, refusals: &mut Vec<Refusal>) -> Option<Colours> {
    let raw = object.get(name)?;
    let (colours, found) = theme::read_colours(raw, &ACCOUNT);
    let not_object = found.iter().any(|refusal| refusal.code == "not_object");
    refusals.extend(found.into_iter().map(|refusal| refusal.under(name)));
    (!not_object).then_some(colours)
}

/// `value` as a theme the account keeps, or every reason it is not one. The contrast of each mode is measured only once
/// nothing else is wrong; a wrong layout is its own refusal, after the colours.
pub fn check(value: &Value) -> Result<Checked, Vec<Refusal>> {
    let Some(object) = value.as_object() else {
        return Err(vec![Refusal::new("not_object", "")]);
    };
    let mut refusals: Vec<Refusal> = object
        .keys()
        .filter(|key| !KEYS.contains(&key.as_str()))
        .map(|key| Refusal::new("unknown_field", key.clone()))
        .collect();
    if object.get("version").and_then(Value::as_u64) != Some(1) {
        refusals.push(Refusal::new("bad_version", "version"));
    }
    let name = object.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if !name_ok(name) {
        refusals.push(Refusal::new("bad_name", "name"));
    }
    let description = match object.get("description") {
        None => None,
        Some(raw) => match raw.as_str().filter(|text| description_ok(text)) {
            Some(text) => Some(text.trim().to_string()).filter(|text| !text.is_empty()),
            None => {
                refusals.push(Refusal::new("bad_description", "description"));
                None
            }
        },
    };
    let light = read_mode(object, "light", &mut refusals);
    let dark = read_mode(object, "dark", &mut refusals);
    if light.is_none() && dark.is_none() {
        refusals.push(Refusal::new("no_mode", ""));
    }
    if refusals.is_empty() {
        for (mode, colours, dark) in [("light", &light, false), ("dark", &dark, true)] {
            if let Some(colours) = colours {
                refusals.extend(
                    theme::contrast_refusals(colours, dark, &ACCOUNT)
                        .into_iter()
                        .map(|refusal| refusal.under(mode)),
                );
            }
        }
    }
    if !refusals.is_empty() {
        return Err(refusals);
    }
    let layout = match object.get("layout") {
        None => None,
        Some(raw) => Some(layout::parse(raw).map_err(|refusal| vec![refusal.under("layout")])?),
    };
    Ok(Checked {
        name: name.to_string(),
        description,
        theme: Theme { light, dark, layout },
    })
}

/// The theme as the server stores it.
pub fn to_json(checked: &Checked) -> Value {
    let mut out = Map::new();
    out.insert("version".into(), Value::from(1));
    out.insert("name".into(), Value::from(checked.name.clone()));
    if let Some(description) = &checked.description {
        out.insert("description".into(), Value::from(description.clone()));
    }
    if let Some(light) = &checked.theme.light {
        out.insert("light".into(), theme::mode_json(light));
    }
    if let Some(dark) = &checked.theme.dark {
        out.insert("dark".into(), theme::mode_json(dark));
    }
    if let Some(layout) = &checked.theme.layout {
        out.insert("layout".into(), layout::to_json(layout));
    }
    Value::Object(out)
}
