use serde_json::json;

use super::*;

fn account(selected: &str, theme: Value) -> Value {
    json!({ "selected": selected, "imported": [{ "id": "custom-mine", "theme": theme }], "version": 3 })
}

#[test]
fn an_imported_theme_paints_its_mode_and_leaves_the_other() {
    let theme = from_account(&account(
        "custom-mine",
        json!({ "version": 1, "name": "Mine", "dark": { "nx-bg": "#101820", "nx-fg": "#E8E8E8", "nx-hover": "#ffffff14" } }),
    ))
    .expect("a theme");
    let dark = paint(Palette::solid_for(true), &theme);
    assert_eq!(dark.background, gpui_kit::rgb(0x101820).into());
    assert_eq!(dark.foreground, gpui_kit::rgb(0xe8e8e8).into());
    assert_eq!(dark.secondary, dark.foreground);
    assert_eq!(dark.menu_hover, gpui_kit::rgba(0xffffff14).into());
    // Status colours keep their meaning.
    assert_eq!(dark.status_failed, Palette::solid_for(true).status_failed);
    let light = Palette::solid_for(false);
    assert_eq!(paint(light, &theme).background, light.background);
}

#[test]
fn unreadable_text_refuses_the_whole_theme() {
    let grey_on_grey = json!({ "light": { "nx-bg": "#777777", "nx-fg": "#888888" } });
    assert_eq!(parse(&grey_on_grey), None);
    // One side of a pair checks against Nexus's own other side: white text on Nexus's near-white page.
    assert_eq!(parse(&json!({ "light": { "nx-fg": "#ffffff" } })), None);
}

#[test]
fn anything_but_known_tokens_and_hex_colours_is_refused() {
    for mode in [
        json!({ "nx-bg": "red" }),
        json!({ "nx-bg": "#12345" }),
        json!({ "font": "#000000" }),
        json!({ "nx-bg": 255 }),
        json!({}),
    ] {
        assert_eq!(parse(&json!({ "dark": mode.clone() })), None, "{mode}");
    }
    assert_eq!(parse(&json!({ "name": "No colours" })), None);
}

#[test]
fn the_account_choice_resolves_to_a_built_in_none_or_nothing() {
    let harbor = from_account(&json!({ "selected": "harbor", "imported": [] })).expect("harbor");
    assert!(harbor.dark.is_some() && harbor.light.is_none());
    assert!(from_account(&json!({ "selected": "paper" })).is_some_and(|theme| theme.light.is_some()));
    assert!(from_account(&json!({ "selected": "graphite" })).is_some());
    assert_eq!(
        from_account(&account(NEXUS, json!({ "dark": { "nx-bg": "#101820" } }))),
        None
    );
    assert_eq!(
        from_account(&account("custom-other", json!({ "dark": { "nx-bg": "#101820" } }))),
        None
    );
    assert_eq!(
        from_account(&account("Custom-Mine", json!({ "dark": { "nx-bg": "#101820" } }))),
        None
    );
    assert_eq!(from_account(&json!({ "imported": [] })), None);
}
