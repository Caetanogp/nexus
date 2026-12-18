//! What this computer keeps about a theme's layout, in the app's own settings file (`paths.rs`):
//!
//! - `themeLayout`: false once the person reset the layout to Nexus's own (`layout.theme`); absent is on.
//! - `themeDomains`: the domains the person opened from the palette, which a theme's browser may then open on start.
//!
//! And, for trying a layout before Gateway carries one, `theme-layout.json` beside that file.

use std::sync::atomic::{AtomicU8, Ordering};

use serde_json::Value;

use crate::paths;

const ON: &str = "themeLayout";
const DOMAINS: &str = "themeDomains";
/// The most domains kept: the oldest goes first.
const DOMAINS_MAX: usize = 32;

/// `layout_on` in memory, since views read it as they draw: not read yet, off or on.
static LAYOUT_ON: AtomicU8 = AtomicU8::new(UNREAD);
const UNREAD: u8 = 0;
const OFF: u8 = 1;
const YES: u8 = 2;

/// Whether the person wears the theme's layout: on unless they reset it.
pub fn layout_on() -> bool {
    match LAYOUT_ON.load(Ordering::Relaxed) {
        OFF => false,
        YES => true,
        _ => {
            let on = paths::stored_setting(ON)
                .and_then(|value| value.as_bool())
                .unwrap_or(true);
            LAYOUT_ON.store(if on { YES } else { OFF }, Ordering::Relaxed);
            on
        }
    }
}

pub fn save_layout_on(on: bool) -> Result<(), String> {
    paths::try_update_app_settings(|stored| {
        if on {
            stored.remove(ON);
        } else {
            stored.insert(ON.into(), Value::Bool(false));
        }
    })?;
    LAYOUT_ON.store(if on { YES } else { OFF }, Ordering::Relaxed);
    Ok(())
}

/// The domains the person allowed.
pub fn domains() -> Vec<String> {
    paths::stored_setting(DOMAINS)
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

/// Allow `domain` from now on.
pub fn allow_domain(domain: &str) -> Result<(), String> {
    let mut kept = domains();
    if kept.iter().any(|kept| kept == domain) {
        return Ok(());
    }
    kept.push(domain.to_string());
    let start = kept.len().saturating_sub(DOMAINS_MAX);
    let kept = kept.split_off(start);
    paths::try_update_app_settings(|stored| {
        stored.insert(DOMAINS.into(), Value::from(kept));
    })
}

/// `theme-layout.json` beside the app's settings file, as JSON, when there is one.
pub fn local_layout() -> Option<Value> {
    let file = paths::app_settings_file()?.with_file_name("theme-layout.json");
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}
