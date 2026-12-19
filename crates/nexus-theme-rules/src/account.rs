//! The account's colour theme choice: `{ selected, imported: [{ id, theme }], version }`. `selected` names Nexus's own
//! look ([`NEXUS`]), a built-in ([`crate::builtin`]) or one of the imported themes.

use serde_json::Value;

use crate::builtin;
use crate::refusal::Refusal;
use crate::theme::{self, Theme};
use crate::tokens::ACCOUNT;

/// The id of Nexus's own look: no theme.
pub const NEXUS: &str = "nexus";

/// The most imported themes an account keeps.
pub const MAX_IMPORTED: usize = 8;

/// Nexus's look and the themes that ship with it, with their names, in the order Settings lists them.
pub const BUILT_IN: &[(&str, &str)] = &[
    (NEXUS, "Nexus"),
    ("graphite", "Graphite"),
    ("paper", "Paper"),
    ("harbor", "Harbor"),
];

/// An imported theme's id: `custom-` and 1 to 48 of `a-z`, `0-9` and `-`.
pub fn is_custom_id(id: &str) -> bool {
    id.strip_prefix("custom-").is_some_and(|rest| {
        (1..=48).contains(&rest.len())
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

/// The account's record. Each imported theme is kept as the account sent it, so a save never drops one an app cannot
/// wear.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub selected: String,
    /// `(id, theme)`, at most [`MAX_IMPORTED`], each with a custom id.
    pub imported: Vec<(String, Value)>,
}

/// What the choice puts on.
#[derive(Debug, Clone, PartialEq)]
pub struct Worn {
    pub id: String,
    pub theme: Theme,
}

/// The record from the account's answer. An imported entry without a custom id or a theme is left out; past
/// [`MAX_IMPORTED`], the rest are.
pub fn read(answer: &Value) -> Result<Record, Refusal> {
    let selected = answer
        .get("selected")
        .and_then(Value::as_str)
        .ok_or_else(|| Refusal::new("bad_account", "selected"))?
        .to_string();
    let imported = answer
        .get("imported")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|entry| {
                    let id = entry.get("id")?.as_str()?;
                    let theme = entry.get("theme")?;
                    is_custom_id(id).then(|| (id.to_string(), theme.clone()))
                })
                .take(MAX_IMPORTED)
                .collect()
        })
        .unwrap_or_default();
    Ok(Record { selected, imported })
}

impl Record {
    /// The theme `selected` puts on: `None` for Nexus's own look. Refused when the account offers no such theme, or
    /// when the imported theme it names does not check out.
    pub fn resolve(&self) -> Result<Option<Worn>, Refusal> {
        let id = self.selected.as_str();
        if id == NEXUS {
            return Ok(None);
        }
        if builtin::IDS.contains(&id) {
            let theme = builtin::find(id).ok_or_else(|| Refusal::new("unknown_choice", id))?;
            return Ok(Some(Worn {
                id: id.to_string(),
                theme,
            }));
        }
        let raw = self
            .imported
            .iter()
            .find(|(imported, _)| imported == id)
            .map(|(_, raw)| raw)
            .ok_or_else(|| Refusal::new("unknown_choice", id))?;
        let theme = theme::parse(raw, &ACCOUNT).map_err(|refusal| refusal.under(id))?;
        Ok(Some(Worn {
            id: id.to_string(),
            theme,
        }))
    }
}
