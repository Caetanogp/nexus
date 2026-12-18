//! The colour theme choice on the person's account: `{ selected, imported }`, the copy web keeps at
//! Gateway's `/v1/theme`. Settings shows these choices; picking one
//! wears it at once and sends the same record back. With theme sync off, the same record is kept on this computer
//! instead, and the account is neither read nor written.
//!
//! Every imported theme is kept as the account sent it, so a save never drops one the app cannot wear: the picker only
//! lists the ones that pass `colour_theme::parse`.

#[cfg(not(any(test, feature = "test-support")))]
use std::sync::RwLock;

use serde_json::{Value, json};

use crate::colour_theme::{self, ColourTheme, NEXUS};

/// The most imported themes a person keeps (web's `MAX_IMPORTED`).
pub const MAX_IMPORTED: usize = 8;

/// Nexus's look and the themes that ship with it, by the ids web keeps, with their names.
const BUILT_IN: &[(&str, &str)] = &[
    (NEXUS, "Nexus"),
    ("graphite", "Graphite"),
    ("paper", "Paper"),
    ("harbor", "Harbor"),
];

/// The longest name the picker shows.
const NAME_MAX: usize = 40;

/// One theme Settings offers.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub id: String,
    pub name: String,
    /// `None`: Nexus's own look.
    pub theme: Option<ColourTheme>,
}

/// The account's record: the id worn, and each imported theme as `{ id, theme }`.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub selected: String,
    imported: Vec<(String, Value)>,
}

impl Account {
    /// Nexus's own look and no imported theme: where a computer that keeps its own theme starts.
    pub fn nexus() -> Account {
        Account {
            selected: NEXUS.to_string(),
            imported: Vec::new(),
        }
    }

    /// The record from Gateway's answer, or `None` when it is not the shape Gateway sends.
    pub fn read(answer: &Value) -> Option<Account> {
        let selected = answer.get("selected")?.as_str()?.to_string();
        let imported = answer
            .get("imported")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|entry| {
                        let id = entry.get("id")?.as_str()?;
                        let theme = entry.get("theme")?;
                        colour_theme::is_custom_id(id).then(|| (id.to_string(), theme.clone()))
                    })
                    .take(MAX_IMPORTED)
                    .collect()
            })
            .unwrap_or_default();
        Some(Account { selected, imported })
    }

    /// Nexus, the built-ins, then each imported theme the app can wear, in the account's order.
    pub fn choices(&self) -> Vec<Choice> {
        let built_in = BUILT_IN.iter().map(|(id, name)| Choice {
            id: (*id).to_string(),
            name: (*name).to_string(),
            theme: crate::colour_theme_builtin::find(id),
        });
        let imported = self.imported.iter().filter_map(|(id, raw)| {
            Some(Choice {
                id: id.clone(),
                name: name_of(raw),
                theme: Some(colour_theme::parse(raw)?),
            })
        });
        built_in.chain(imported).collect()
    }

    /// What `id` wears: `Some(None)` for Nexus's look, `None` when the account offers no such theme.
    pub fn theme_of(&self, id: &str) -> Option<Option<ColourTheme>> {
        self.choices()
            .into_iter()
            .find(|choice| choice.id == id)
            .map(|choice| choice.theme)
    }

    /// The theme the account wears now, or `None` for Nexus's look or a theme the app cannot wear.
    pub fn worn(&self) -> Option<ColourTheme> {
        self.theme_of(&self.selected).flatten()
    }

    /// The record `PUT /v1/theme` takes: imported entries are `{ id, theme }` only, as Gateway refuses any other key.
    pub fn body(&self) -> Value {
        let imported: Vec<Value> = self
            .imported
            .iter()
            .map(|(id, theme)| json!({ "id": id, "theme": theme }))
            .collect();
        json!({ "selected": self.selected, "imported": imported })
    }
}

/// A theme's own name, trimmed and cut to [`NAME_MAX`], or a plain one when it has none.
fn name_of(raw: &Value) -> String {
    raw.get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(
            || "Imported theme".to_string(),
            |name| name.chars().take(NAME_MAX).collect(),
        )
}

#[cfg(not(any(test, feature = "test-support")))]
static KNOWN: RwLock<Option<Account>> = RwLock::new(None);

// Per thread in tests, as `colour_theme`'s worn theme.
#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static KNOWN: std::cell::RefCell<Option<Account>> = const { std::cell::RefCell::new(None) };
}

/// The account's record as the app last read or saved it.
#[cfg(not(any(test, feature = "test-support")))]
pub fn known() -> Option<Account> {
    KNOWN.read().ok().and_then(|known| known.clone())
}

/// Keep `account` as the record the next save starts from.
#[cfg(not(any(test, feature = "test-support")))]
pub fn remember(account: Option<Account>) {
    *KNOWN.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = account;
}

/// The account's record as the app last read or saved it.
#[cfg(any(test, feature = "test-support"))]
pub fn known() -> Option<Account> {
    KNOWN.with_borrow(Clone::clone)
}

/// Keep `account` as the record the next save starts from.
#[cfg(any(test, feature = "test-support"))]
pub fn remember(account: Option<Account>) {
    KNOWN.set(account);
}

#[cfg(test)]
#[path = "colour_theme_account_tests.rs"]
mod tests;
