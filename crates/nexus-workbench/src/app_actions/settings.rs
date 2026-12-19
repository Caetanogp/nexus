//! The settings agents may read and change: an allowlist, read by `setting.get` and changed by `setting.set`. A key
//! not on the list does not exist for agents: it is never read or written, and naming it is `bad_input`. Each key is
//! a Settings field's anchor (the desktop's `settings_registry.rs`), with its scope and the values it takes
//! ([`Key::check`]).
//!
//! The values live where the person's Settings keep them: the app's own settings file on this computer, and the
//! shared `settings.json`, which only the store's owner writes while the app runs. Both are kept by the app's window
//! process, so both actions run in a window ([`super::window`]). The window reads each key with its getter and
//! changes it with the setter its Settings control calls, so an open Settings page shows the change. With no window
//! open the answer is `ui_unavailable`; a value managed policy holds is refused with `policy_locked`.
//!
//! Never on the list: accounts, keys, MCP servers, hooks, permissions, trust, scripts and outside access.

use serde_json::{Map, Value, json};

use super::Targets;
use super::store::{bad, text};
use super::window::WindowCommand;
use crate::linked::OrchError;

/// Where a setting applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// This computer.
    Device,
    /// The person, on every computer they sign in on.
    You,
    /// One project.
    Project,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Scope::Device => "device",
            Scope::You => "you",
            Scope::Project => "project",
        }
    }
}

/// The values a setting takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Bool,
    /// One of these names.
    Choice(&'static [&'static str]),
    /// A number from `min` to `max`.
    Number {
        min: f64,
        max: f64,
    },
}

/// One number of a custom value: its name, its lowest and its highest.
pub type Field = (&'static str, f64, f64);

/// A setting on the allowlist.
#[derive(Debug)]
pub struct Key {
    /// Stable: the Settings field's anchor (`theme`, `open-at-login`).
    pub id: &'static str,
    /// One line an agent reads.
    pub summary: &'static str,
    pub scope: Scope,
    pub kind: Kind,
    /// A value off the choices, as an object of these numbers (Transparency's Fine-tune). Empty: none.
    pub custom: &'static [Field],
}

/// Every setting agents may read and change, in the order `setting.get` lists them.
pub const KEYS: &[Key] = &[
    Key {
        id: "theme",
        summary: "The app's theme: follow the system, light or dark.",
        scope: Scope::Device,
        kind: Kind::Choice(&["system", "light", "dark"]),
        custom: &[],
    },
    Key {
        id: "transparency",
        summary: "How much of the desktop shows through the window: a preset, or see_through and blur.",
        scope: Scope::Device,
        kind: Kind::Choice(&["opaque", "frost", "glass"]),
        custom: &[("see_through", 0., 100.), ("blur", 0., 100.)],
    },
    Key {
        id: "text-size",
        summary: "The app's zoom: 1 is 100%, in steps of 0.1.",
        scope: Scope::Device,
        kind: Kind::Number { min: 0.5, max: 2. },
        custom: &[],
    },
    Key {
        id: "reduce-motion",
        summary: "Show things in place, without animations.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
    Key {
        id: "found-setting",
        summary: "How a setting picked in Search settings shows where it is: a line traced around it, its edge, a fill, the rest of the page stepping back, its name rising, or no mark.",
        scope: Scope::Device,
        kind: Kind::Choice(&["trace", "edge", "fill", "step-back", "rise", "off"]),
        custom: &[],
    },
    Key {
        id: "agent-logos",
        summary: "Show each session's agent as its logo in the sidebar.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
    Key {
        id: "pin-prompt",
        summary: "Scrolled up in a session, keep the message being answered at the top.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
    Key {
        id: "show-team",
        summary: "Show the Team section, who on the team is online, above the person's name in the sidebar.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
    Key {
        id: "new-design",
        summary: "Show the new sidebar: a rail of tabs (Work, Chat, Inbox, Board, Artifacts) beside the picked tab's list.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
    Key {
        id: "new-session-section",
        summary: "Show a section chip in New session, to pick the section the new session goes in.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
    Key {
        id: "notifications",
        summary: "Notify on this computer when a session needs the person.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
    Key {
        id: "open-at-login",
        summary: "Open Nexus when the person signs in to this computer.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
    Key {
        id: "follow-edits",
        summary: "Changes opens each file the agent edits.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
    Key {
        id: "watch-pull-requests",
        summary: "Check each session's pull request in the background and tell the person what needs fixing.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
    Key {
        id: "settle-merged",
        summary: "A session whose pull request merges moves to Settled on its own.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
    Key {
        id: "archive-merged",
        summary: "A session whose pull request merges goes to Archived, not Settled.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
    Key {
        id: "keep-awake",
        summary: "Keep this computer awake while agents work.",
        scope: Scope::Device,
        kind: Kind::Bool,
        custom: &[],
    },
];

/// The setting with this id.
pub fn key(id: &str) -> Option<&'static Key> {
    KEYS.iter().find(|key| key.id == id)
}

fn unknown(id: &str) -> OrchError {
    bad(format!(
        "No setting is {id} for agents. setting.get with no key lists the ones there are."
    ))
}

impl Key {
    /// What it takes, in words: "true or false", "one of system, light, dark".
    fn takes(&self) -> String {
        let plain = match self.kind {
            Kind::Bool => "true or false".to_string(),
            Kind::Choice(choices) => format!("one of {}", choices.join(", ")),
            Kind::Number { min, max } => format!("a number from {min} to {max}"),
        };
        if self.custom.is_empty() {
            return plain;
        }
        let fields: Vec<String> = self
            .custom
            .iter()
            .map(|(name, min, max)| format!("{name} {min} to {max}"))
            .collect();
        format!("{plain}, or an object of {}", fields.join(", "))
    }

    /// `value` as the setting keeps it, or `bad_input` that says what it takes. Choices ignore case and spaces around
    /// them; a number is kept as a decimal, so the same number always compares equal.
    pub fn check(&self, value: &Value) -> Result<Value, OrchError> {
        let wrong = || bad(format!("{} takes {}.", self.id, self.takes()));
        let number = |value: Option<&Value>, min: f64, max: f64| {
            value
                .and_then(Value::as_f64)
                .filter(|number| (min..=max).contains(number))
                .map(|number| json!(number))
        };
        match (self.kind, value) {
            (Kind::Bool, Value::Bool(_)) => Ok(value.clone()),
            (Kind::Choice(choices), Value::String(name)) => {
                let name = name.trim().to_lowercase();
                choices
                    .iter()
                    .find(|choice| **choice == name)
                    .map(|choice| json!(choice))
                    .ok_or_else(wrong)
            }
            (Kind::Number { min, max }, Value::Number(_)) => number(Some(value), min, max).ok_or_else(wrong),
            (_, Value::Object(fields)) if !self.custom.is_empty() && fields.len() == self.custom.len() => {
                let mut kept = Map::new();
                for (name, min, max) in self.custom {
                    kept.insert(
                        (*name).to_string(),
                        number(fields.get(*name), *min, *max).ok_or_else(wrong)?,
                    );
                }
                Ok(Value::Object(kept))
            }
            _ => Err(wrong()),
        }
    }

    /// What `setting.get` tells of it, beside its value.
    pub fn describe(&self) -> Value {
        let mut described = json!({"key": self.id, "summary": self.summary, "scope": self.scope.label()});
        match self.kind {
            Kind::Bool => described["type"] = json!("boolean"),
            Kind::Choice(choices) => {
                described["type"] = json!("choice");
                described["values"] = json!(choices);
            }
            Kind::Number { min, max } => {
                described["type"] = json!("number");
                described["min"] = json!(min);
                described["max"] = json!(max);
            }
        }
        if !self.custom.is_empty() {
            let fields: Map<String, Value> = self
                .custom
                .iter()
                .map(|(name, min, max)| ((*name).to_string(), json!([min, max])))
                .collect();
            described["custom"] = Value::Object(fields);
        }
        described
    }
}

/// The setting named under `key` in a call's arguments.
fn named(args: &Map<String, Value>) -> Result<Option<&'static Key>, OrchError> {
    match text(args, "key")?.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => key(id).map(Some).ok_or_else(|| unknown(id)),
        None => Ok(None),
    }
}

pub(super) fn get_args() -> Value {
    json!({"type": "object", "properties": {"key": {"type": "string",
        "description": "One setting. Omitted lists every setting agents may change, with its value."}},
        "additionalProperties": false})
}

/// `setting.get`: one setting, or every one on the list.
pub(super) fn get(_: &dyn Targets, args: &Map<String, Value>) -> Result<WindowCommand, OrchError> {
    let keys = match named(args)? {
        Some(key) => vec![key.id.to_string()],
        None => KEYS.iter().map(|key| key.id.to_string()).collect(),
    };
    Ok(WindowCommand::ReadSettings { keys })
}

pub(super) fn set_args() -> Value {
    json!({"type": "object", "properties": {
        "key": {"type": "string", "description": "A setting from setting.get."},
        "value": {"description": "A value the setting takes, as setting.get lists."},
    }, "required": ["key", "value"], "additionalProperties": false})
}

/// `setting.set`: a setting on the list, and a value it takes.
pub(super) fn set(_: &dyn Targets, args: &Map<String, Value>) -> Result<WindowCommand, OrchError> {
    let key = named(args)?.ok_or_else(|| bad("key is a setting from setting.get."))?;
    let value = args
        .get("value")
        .filter(|value| !value.is_null())
        .ok_or_else(|| bad(format!("value is what {} takes: {}.", key.id, key.takes())))?;
    Ok(WindowCommand::SetSetting {
        key: key.id.to_string(),
        value: key.check(value)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linked::OrchCode;

    #[test]
    fn keys_are_unique_anchors_and_none_is_sensitive() {
        let mut ids: Vec<&str> = KEYS.iter().map(|key| key.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), KEYS.len(), "each key once");
        for key in KEYS {
            assert!(
                key.id.chars().all(|c| c.is_ascii_lowercase() || c == '-'),
                "{} is a Settings anchor",
                key.id
            );
            for never in [
                "account",
                "key",
                "token",
                "mcp",
                "server",
                "hook",
                "permission",
                "trust",
                "script",
                "outside",
            ] {
                assert!(!key.id.contains(never), "{} is never on the list", key.id);
            }
        }
    }

    #[test]
    fn a_value_is_checked_against_its_kind() {
        let theme = key("theme").expect("theme");
        assert_eq!(theme.check(&json!(" Dark ")).ok(), Some(json!("dark")));
        for wrong in [json!("blue"), json!(true), json!(1), json!({"a": 1})] {
            let refused = theme.check(&wrong).expect_err("refused");
            assert_eq!(refused.code, OrchCode::BadInput);
            assert!(refused.message.contains("system, light, dark"), "{}", refused.message);
        }
        let login = key("open-at-login").expect("open-at-login");
        assert_eq!(login.check(&json!(false)).ok(), Some(json!(false)));
        assert!(login.check(&json!("false")).is_err());
        let size = key("text-size").expect("text-size");
        assert_eq!(size.check(&json!(1.2)).ok(), Some(json!(1.2)));
        assert!(size.check(&json!(0.4)).is_err());
        let transparency = key("transparency").expect("transparency");
        assert_eq!(transparency.check(&json!("Glass")).ok(), Some(json!("glass")));
        assert_eq!(
            transparency.check(&json!({"see_through": 85, "blur": 25})).ok(),
            Some(json!({"see_through": 85.0, "blur": 25.0}))
        );
        assert!(transparency.check(&json!({"see_through": 85})).is_err());

        let size = Key {
            id: "size",
            summary: "",
            scope: Scope::Device,
            kind: Kind::Number { min: 0.5, max: 2. },
            custom: &[],
        };
        assert_eq!(size.check(&json!(1)).ok(), Some(json!(1.0)), "kept as a decimal");
        assert!(size.check(&json!(3)).is_err());
        let level = Key {
            id: "level",
            summary: "",
            scope: Scope::Device,
            kind: Kind::Choice(&["low", "high"]),
            custom: &[("a", 0., 100.), ("b", 0., 100.)],
        };
        assert_eq!(
            level.check(&json!({"a": 10, "b": 20})).ok(),
            Some(json!({"a": 10.0, "b": 20.0}))
        );
        for wrong in [json!({"a": 10}), json!({"a": 10, "b": 200}), json!({"a": 1, "c": 2})] {
            assert!(level.check(&wrong).is_err(), "{wrong}");
        }
        assert_eq!(
            level.describe()["custom"],
            json!({"a": [0.0, 100.0], "b": [0.0, 100.0]})
        );
    }

    struct None_;

    impl Targets for None_ {
        fn session(&self, _: &str) -> Result<crate::store::ThreadRecord, OrchError> {
            Err(bad("none"))
        }
        fn sessions(&self) -> Result<Vec<crate::store::ThreadRecord>, OrchError> {
            Ok(Vec::new())
        }
        fn project(&self, _: &str) -> Result<crate::event::Project, OrchError> {
            Err(bad("none"))
        }
        fn projects(&self) -> Result<Vec<crate::event::Project>, OrchError> {
            Ok(Vec::new())
        }
    }

    fn args(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn get_lists_every_key_or_one_and_an_unknown_key_does_not_exist() {
        assert_eq!(
            get(&None_, &Map::new()).ok(),
            Some(WindowCommand::ReadSettings {
                keys: KEYS.iter().map(|key| key.id.to_string()).collect()
            })
        );
        assert_eq!(
            get(&None_, &args(json!({"key": "theme"}))).ok(),
            Some(WindowCommand::ReadSettings {
                keys: vec!["theme".into()]
            })
        );
        for hidden in ["mcp-servers", "hooks", "outside-access", "THEME"] {
            let refused = get(&None_, &args(json!({"key": hidden}))).expect_err("refused");
            assert_eq!(refused.code, OrchCode::BadInput);
            assert!(
                refused.message.contains("setting.get with no key"),
                "{}",
                refused.message
            );
        }
    }

    #[test]
    fn set_needs_a_listed_key_and_a_value_it_takes() {
        assert_eq!(
            set(&None_, &args(json!({"key": "theme", "value": "Light"}))).ok(),
            Some(WindowCommand::SetSetting {
                key: "theme".into(),
                value: json!("light")
            })
        );
        for wrong in [
            json!({"value": "dark"}),
            json!({"key": "theme"}),
            json!({"key": "theme", "value": null}),
            json!({"key": "hooks", "value": []}),
            json!({"key": "open-at-login", "value": "yes"}),
        ] {
            let refused = set(&None_, &args(wrong.clone())).expect_err("refused");
            assert_eq!(refused.code, OrchCode::BadInput, "{wrong}");
        }
    }
}
