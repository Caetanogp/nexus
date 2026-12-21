//! The account's colour theme choice: `{ selected, imported: [{ id, theme }], version }`. `selected` names Nexus's own
//! look ([`NEXUS`]), one of the imported themes, or the slug of a built-in or catalog theme. Checked as the server
//! checks it, so an app accepts exactly the records the server keeps.

use serde_json::Value;

use crate::account_theme;
use crate::builtin;
use crate::refusal::Refusal;
use crate::theme::Theme;

/// The id of Nexus's own look: no theme.
pub const NEXUS: &str = "nexus";

/// The most imported themes an account keeps. More is refused, never cut.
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

/// A built-in or catalog theme's id: a lower-case slug of 1 to 64, starting with a letter.
pub fn is_slug(id: &str) -> bool {
    id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The account's record. Each imported theme is kept in the form the server stores ([`account_theme::to_json`]), so a
/// save sends back exactly what was read.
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

/// The record from the account's answer, or every reason it is not one the server would keep. The answer may carry
/// its `version` (the record's ETag); a body for `PUT /v1/theme` is checked by [`check_write`].
pub fn check(answer: &Value) -> Result<Record, Vec<Refusal>> {
    check_keys(answer, &["selected", "imported", "version"])
}

/// A body for `PUT /v1/theme`: `selected` and `imported` only. The version travels in `If-Match`, so a `version` key
/// is refused, as the server refuses it.
pub fn check_write(body: &Value) -> Result<Record, Vec<Refusal>> {
    check_keys(body, &["selected", "imported"])
}

fn check_keys(answer: &Value, allowed: &[&str]) -> Result<Record, Vec<Refusal>> {
    let one = |code: &'static str, at: &str| Err(vec![Refusal::new(code, at)]);
    let Some(object) = answer.as_object() else {
        return one("bad_account", "");
    };
    if let Some(extra) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return one("unknown_field", extra);
    }
    let Some(selected) = object.get("selected").and_then(Value::as_str) else {
        return one("bad_account", "selected");
    };
    let list: &[Value] = match object.get("imported") {
        None => &[],
        Some(Value::Array(list)) => list,
        Some(_) => return one("bad_account", "imported"),
    };
    if list.len() > MAX_IMPORTED {
        return one("too_many_imported", "imported");
    }
    let mut imported: Vec<(String, Value)> = Vec::new();
    for entry in list {
        let Some(id) = entry.get("id").and_then(Value::as_str).filter(|id| is_custom_id(id)) else {
            return one("bad_import_id", "imported");
        };
        if imported.iter().any(|(known, _)| known == id) {
            return one("duplicate_import", id);
        }
        if entry
            .as_object()
            .is_some_and(|fields| fields.keys().any(|key| key != "id" && key != "theme"))
        {
            return one("unknown_field", "imported");
        }
        let checked = account_theme::check(entry.get("theme").unwrap_or(&Value::Null)).map_err(|refusals| {
            refusals
                .into_iter()
                .map(|refusal| refusal.under(id))
                .collect::<Vec<_>>()
        })?;
        imported.push((id.to_string(), account_theme::to_json(&checked)));
    }
    let known = selected == NEXUS
        || imported.iter().any(|(id, _)| id == selected)
        || (is_slug(selected) && !is_custom_id(selected));
    if !known {
        return one("unknown_choice", selected);
    }
    Ok(Record {
        selected: selected.to_string(),
        imported,
    })
}

/// [`check`], with only its first refusal.
pub fn read(answer: &Value) -> Result<Record, Refusal> {
    check(answer).map_err(|mut refusals| refusals.swap_remove(0))
}

impl Record {
    /// The theme `selected` puts on: `None` for Nexus's own look, and for a built-in or catalog slug this app does not
    /// hold (an app falls back to Nexus's look for one it does not have). Refused when it names an imported theme the
    /// record lacks, or one that does not check out.
    pub fn resolve(&self) -> Result<Option<Worn>, Refusal> {
        let id = self.selected.as_str();
        if id == NEXUS {
            return Ok(None);
        }
        if let Some(theme) = builtin::find(id) {
            return Ok(Some(Worn {
                id: id.to_string(),
                theme,
            }));
        }
        if !is_custom_id(id) {
            return Ok(None);
        }
        let raw = self
            .imported
            .iter()
            .find(|(imported, _)| imported == id)
            .map(|(_, raw)| raw)
            .ok_or_else(|| Refusal::new("unknown_choice", id))?;
        let checked = account_theme::check(raw).map_err(|mut refusals| refusals.swap_remove(0).under(id))?;
        Ok(Some(Worn {
            id: id.to_string(),
            theme: checked.theme,
        }))
    }
}
