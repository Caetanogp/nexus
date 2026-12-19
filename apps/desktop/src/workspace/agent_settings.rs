//! The window's half of agents' settings (`nexus_workbench::app_actions::settings`): for each key on the allowlist,
//! how this build reads it and the setter its Settings control calls, so an open Settings page shows an agent's change
//! as it shows the person's. `dispatch.rs` answers `ReadSettings` and `SetSetting` here.
//!
//! The window checks again what the store's owner checked: the key is on the list and the value is one it takes. A
//! value managed policy holds (`services/managed.rs`) is refused with `policy_locked`, as its Settings row shows "Set
//! by your organization" and takes no click. A shared setting changes only while this build owns the store, as on its
//! Settings page; a saved change reaches the open App and Keep awake pages through `desktop_settings::Changed`.

use std::time::Instant;

use gpui_kit::*;
use nexus_desktop_core::policy::Policy;
use nexus_desktop_core::settings::Settings;
use nexus_workbench::app_actions::settings::{self as allowed, Key};
use nexus_workbench::linked::{OrchCode, OrchError};
use serde_json::{Value, json};

use super::settings_shell::RowStatus;
use super::{ThemeChoice, Workspace};
use crate::frost::{Frost, Transparency};

/// One key's getter and setter in this window.
struct Setting {
    id: &'static str,
    /// The value as the Settings page shows it, in the form [`Key::check`] keeps.
    get: fn(&Workspace, &App) -> Value,
    /// The Settings control's own setter, with a value [`Key::check`] kept. Answers why it did not change.
    set: fn(&mut Workspace, &Value, &mut Window, &mut Context<Workspace>) -> Result<(), String>,
    /// Whether managed policy holds the value on this computer.
    locked: fn(&Policy) -> bool,
}

fn never(_: &Policy) -> bool {
    false
}

fn flag(value: &Value) -> Result<bool, String> {
    value.as_bool().ok_or_else(|| "It takes true or false.".to_string())
}

/// The Nexus app's shared `settings.json`, as last saved.
fn shared() -> Settings {
    crate::desktop_settings::load()
}

/// Save a change to the shared `settings.json` as the App page's switches do (`desktop_settings::update`, only while
/// this build owns the store), then tell the workspace and every open Settings page (`desktop_settings::Changed`).
fn save_shared(
    workspace: &mut Workspace,
    change: impl FnOnce(&mut Settings),
    cx: &mut Context<Workspace>,
) -> Result<(), String> {
    let (settings, ()) = crate::desktop_settings::update(|settings| {
        change(settings);
        Ok(())
    })?;
    workspace.settings_saved(&settings);
    crate::desktop_settings::Changed::publish(&settings, cx);
    Ok(())
}

/// Transparency as `setting.get` tells it: the preset's name, or the Fine-tune values.
fn transparency_value(frost: Frost) -> Value {
    match frost.preset() {
        Some(level) => json!(level.label().to_lowercase()),
        None => json!({"see_through": f64::from(frost.see_through), "blur": f64::from(frost.blur)}),
    }
}

/// A value [`Key::check`] kept for transparency, as the Settings page's presets and Fine-tune sliders set it.
fn transparency_of(value: &Value) -> Option<Frost> {
    match value {
        Value::String(name) => Transparency::ALL
            .into_iter()
            .find(|level| level.label().eq_ignore_ascii_case(name))
            .map(Frost::from),
        Value::Object(fields) => {
            let part = |name: &str| {
                fields
                    .get(name)
                    .and_then(Value::as_f64)
                    .map(|number| number.round().clamp(0., f64::from(Frost::MAX)) as u8)
            };
            part("see_through")
                .zip(part("blur"))
                .map(|(see_through, blur)| Frost::new(see_through, blur))
        }
        _ => None,
    }
}

const SETTINGS: &[Setting] = &[
    Setting {
        id: "theme",
        get: |workspace, _| {
            json!(match workspace.theme {
                ThemeChoice::System => "system",
                ThemeChoice::Light => "light",
                ThemeChoice::Dark => "dark",
            })
        },
        set: |workspace, value, _, cx| {
            let choice = match value.as_str() {
                Some("light") => ThemeChoice::Light,
                Some("dark") => ThemeChoice::Dark,
                Some("system") => ThemeChoice::System,
                _ => return Err("It takes system, light or dark.".into()),
            };
            workspace.set_theme(choice, cx);
            Ok(())
        },
        locked: never,
    },
    Setting {
        id: "transparency",
        get: |_, _| transparency_value(crate::frost::chosen()),
        set: |workspace, value, _, cx| {
            let frost = transparency_of(value).ok_or("It takes opaque, frost, glass, or see_through and blur.")?;
            workspace.set_frost(frost, cx);
            Ok(())
        },
        locked: never,
    },
    Setting {
        id: "text-size",
        get: |_, _| json!((f64::from(gpui::ui_zoom()) * 100.).round() / 100.),
        set: |_, value, _, cx| {
            let zoom = value.as_f64().ok_or("It takes a number from 0.5 to 2.")?;
            crate::zoom::set(zoom as f32, cx);
            Ok(())
        },
        locked: never,
    },
    Setting {
        id: "reduce-motion",
        get: |_, _| json!(crate::paths::reduce_motion()),
        set: |_, value, _, cx| crate::zoom::set_reduce_motion(flag(value)?, cx),
        locked: never,
    },
    Setting {
        id: super::found_mark_setting::ANCHOR,
        get: |_, cx| json!(nexus_desktop_ui::found_mark::current(cx).style.key()),
        set: |workspace, value, _, cx| {
            let style = value
                .as_str()
                .and_then(nexus_desktop_ui::found_mark::Style::parse)
                .ok_or("It takes trace, edge, fill, step-back, rise or off.")?;
            let mark = nexus_desktop_ui::found_mark::FoundMark {
                style,
                ..nexus_desktop_ui::found_mark::current(cx)
            };
            super::found_mark_setting::FoundTune::choose(workspace, mark, cx);
            Ok(())
        },
        locked: never,
    },
    Setting {
        id: "agent-logos",
        get: |_, _| json!(crate::paths::agent_logos()),
        set: |_, value, _, cx| {
            crate::paths::save_agent_logos(flag(value)?)?;
            // Every session row reads it while it draws, in every window.
            cx.refresh_windows();
            Ok(())
        },
        locked: never,
    },
    Setting {
        id: "pin-prompt",
        get: |_, _| json!(crate::paths::pin_prompt()),
        set: |_, value, _, cx| {
            crate::paths::save_pin_prompt(flag(value)?)?;
            // The transcript draws in a view of its own, in every window.
            cx.refresh_windows();
            Ok(())
        },
        locked: never,
    },
    Setting {
        id: "show-team",
        get: |_, _| json!(crate::paths::sidebar_team()),
        set: |_, value, _, cx| {
            crate::paths::save_sidebar_team(flag(value)?)?;
            // The sidebar draws in a view of its own, in every window.
            cx.refresh_windows();
            Ok(())
        },
        locked: never,
    },
    Setting {
        id: "new-design",
        get: |_, _| json!(crate::paths::new_design()),
        set: |_, value, _, cx| {
            crate::paths::save_new_design(flag(value)?)?;
            // The sidebar draws in a view of its own, in every window.
            cx.refresh_windows();
            Ok(())
        },
        locked: never,
    },
    Setting {
        id: "new-session-section",
        get: |_, _| json!(crate::paths::new_session_section()),
        set: |_, value, _, cx| {
            crate::paths::save_new_session_section(flag(value)?)?;
            // New session may be open in any window.
            cx.refresh_windows();
            Ok(())
        },
        locked: never,
    },
    Setting {
        id: "notifications",
        get: |_, _| json!(nexus_desktop_core::notify_rules::sessions_on(&shared())),
        set: |workspace, value, _, cx| {
            let on = flag(value)?;
            // Notifications' "Sessions" switch, through the state its page shows.
            match workspace
                .settings
                .this_computer
                .change(|settings| settings.session_notifications = Some(on))
            {
                Some(true) => {
                    workspace.set_row_status("notify-sessions", RowStatus::Saved(Instant::now()), cx);
                    Ok(())
                }
                Some(false) => Err("The settings file could not be saved.".into()),
                None => Err(crate::desktop_settings::READ_ONLY.into()),
            }
        },
        locked: never,
    },
    Setting {
        id: "open-at-login",
        get: |_, cx| json!(crate::prefs::launch_at_login(cx)),
        set: |_, value, _, cx| crate::prefs::set_launch_at_login(cx, flag(value)?),
        locked: |policy| policy.launch_at_login.is_some(),
    },
    Setting {
        id: "follow-edits",
        get: |_, _| json!(shared().follows_edits()),
        set: |workspace, value, _, cx| {
            let on = flag(value)?;
            save_shared(workspace, |settings| settings.follow_edits = Some(on), cx)
        },
        locked: never,
    },
    Setting {
        id: "watch-pull-requests",
        get: |_, _| json!(shared().watches_pull_requests()),
        set: |workspace, value, _, cx| {
            let on = flag(value)?;
            save_shared(workspace, |settings| settings.watch_pull_requests = Some(on), cx)?;
            crate::pr_watch::settings_changed();
            Ok(())
        },
        locked: never,
    },
    Setting {
        id: "settle-merged",
        get: |_, _| json!(shared().settles_merged()),
        set: |workspace, value, _, cx| {
            let on = flag(value)?;
            save_shared(workspace, |settings| settings.settle_merged = Some(on), cx)
        },
        locked: never,
    },
    Setting {
        id: "archive-merged",
        get: |_, _| json!(shared().archives_merged()),
        set: |workspace, value, _, cx| {
            let on = flag(value)?;
            save_shared(workspace, |settings| settings.archive_merged = Some(on), cx)
        },
        locked: never,
    },
    Setting {
        id: "keep-awake",
        get: |_, _| json!(shared().keep_awake.unwrap_or(true)),
        set: |workspace, value, _, cx| {
            let on = flag(value)?;
            save_shared(workspace, |settings| settings.keep_awake = Some(on), cx)
        },
        locked: never,
    },
];

/// The key `id` on the allowlist, with this window's getter and setter for it.
fn find(id: &str) -> Result<(&'static Key, &'static Setting), OrchError> {
    let key = allowed::key(id);
    let setting = SETTINGS.iter().find(|setting| setting.id == id);
    match key.zip(setting) {
        Some(found) => Ok(found),
        None => Err(OrchError::new(
            OrchCode::BadInput,
            format!("No setting is {id} for agents. setting.get with no key lists the ones there are."),
        )),
    }
}

/// `setting.get`: each of `keys` described, with its value, and `locked` when managed policy holds it.
pub(super) fn read(workspace: &Workspace, keys: &[String], policy: &Policy, cx: &App) -> Result<Value, OrchError> {
    let mut settings = Vec::with_capacity(keys.len());
    for id in keys {
        let (key, setting) = find(id)?;
        let mut entry = key.describe();
        entry["value"] = (setting.get)(workspace, cx);
        if (setting.locked)(policy) {
            entry["locked"] = json!(true);
        }
        settings.push(entry);
    }
    Ok(json!({ "settings": settings }))
}

/// `setting.set`: `key` to `value` with its Settings control's setter. Answers the value now and the value before,
/// which the undo sets back.
pub(super) fn set(
    workspace: &mut Workspace,
    id: &str,
    value: &Value,
    policy: &Policy,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Value, OrchError> {
    let (key, setting) = find(id)?;
    let value = key.check(value)?;
    if (setting.locked)(policy) {
        return Err(OrchError::new(
            OrchCode::PolicyLocked,
            format!("Managed policy sets {id} on this computer: the person can't change it here either."),
        ));
    }
    let was = (setting.get)(workspace, cx);
    if was != value {
        (setting.set)(workspace, &value, window, cx)
            .map_err(|why| OrchError::new(OrchCode::Failed, format!("{id} did not change. {why}")))?;
    }
    let now = (setting.get)(workspace, cx);
    if now != was {
        // Its row says Saved, as after the person's own change.
        workspace.set_row_status(key.id, RowStatus::Saved(Instant::now()), cx);
    }
    Ok(json!({ "key": id, "value": now, "was": was, "changed": now != was }))
}

#[cfg(test)]
mod tests {
    // Not a glob: `gpui_kit::*` brings its own `test` attribute.
    use super::{OrchCode, SETTINGS, allowed, find};

    /// Every key on the allowlist has a getter and a setter here, and nothing here is off the list.
    #[test]
    fn the_window_has_each_allowed_key_and_no_other() {
        let allowed: Vec<&str> = allowed::KEYS.iter().map(|key| key.id).collect();
        let here: Vec<&str> = SETTINGS.iter().map(|setting| setting.id).collect();
        assert_eq!(here, allowed);
    }

    /// Each key is a Settings field's anchor, so `settings.open` reaches the row that shows it.
    #[test]
    fn each_key_is_a_settings_anchor() {
        use super::super::settings_registry::{Dest, Visibility};
        let anchors: Vec<&str> = Dest::ALL
            .into_iter()
            .flat_map(|dest| dest.fields(&Visibility::all()))
            .map(|field| field.anchor)
            .collect();
        for key in allowed::KEYS {
            assert!(anchors.contains(&key.id), "{} is no Settings anchor", key.id);
        }
    }

    /// Transparency reads as its preset's name or its Fine-tune values, and either sets it back.
    #[test]
    fn transparency_is_a_preset_or_its_fine_tune_values() {
        use super::{Frost, Transparency, transparency_of, transparency_value};
        use serde_json::json;
        assert_eq!(transparency_value(Transparency::Glass.frost()), json!("glass"));
        assert_eq!(transparency_value(Frost::new(0, 30)), json!("opaque"));
        let custom = Frost::new(85, 25);
        assert_eq!(transparency_value(custom), json!({"see_through": 85.0, "blur": 25.0}));
        assert_eq!(transparency_of(&transparency_value(custom)), Some(custom));
        assert_eq!(transparency_of(&json!("frost")), Some(Transparency::Frost.frost()));
        assert_eq!(transparency_of(&json!({"see_through": 85})), None);
    }

    #[test]
    fn managed_policy_locks_open_at_login() {
        use nexus_desktop_core::policy::{Value as Pref, key};
        let forced = crate::managed::tests::policy_of(&[(key::LAUNCH_AT_LOGIN, Pref::Bool(true))], None);
        let free = crate::managed::tests::policy_of(&[], None);
        let (_, login) = find("open-at-login").expect("listed");
        assert!((login.locked)(&forced));
        assert!(!(login.locked)(&free));
        let (_, theme) = find("theme").expect("listed");
        assert!(!(theme.locked)(&forced));
        assert_eq!(
            find("hooks").map(|_| ()).map_err(|error| error.code),
            Err(OrchCode::BadInput)
        );
    }
}
