// Not `super::*`: GPUI's prelude has a `test` attribute of its own.
use super::{
    KEEP_PLANNING, MODES, PLAN_ANSWERS, PermissionMode, SessionAgent, Value, mode_tip, mode_words, next_prompt_mode,
    plan_body, plan_title,
};

/// A menu item's hover is `menu_hover`, which differs from the menu's own color in both themes: the Frost
/// board's selected-row ink, white at 8% in dark and black at 5% in light.
#[test]
fn a_menu_item_hover_shows_on_the_menu_in_both_themes() {
    use crate::palette::{Palette, ThemeChoice};
    use gpui_kit::{Hsla, StyleRefinement, WindowAppearance, rgba};

    for (choice, color) in [(ThemeChoice::Dark, 0xFFFFFF14), (ThemeChoice::Light, 0x0000000D)] {
        let palette = Palette::for_choice(choice, WindowAppearance::Light);
        let hover = super::menu_item_hover(StyleRefinement::default(), palette);
        let expected: Hsla = rgba(color).into();
        assert_eq!(hover.background, Some(expected.into()), "{choice:?}");
        assert_ne!(
            palette.menu, expected,
            "{choice:?}: the hover must differ from the menu"
        );
    }
}

/// JSON from text: `json!` with this much nesting reaches the macro recursion limit.
fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[test]
fn plans_read_by_their_heading() {
    assert_eq!(
        plan_title("\n# Plan: Add the dock\n\nSteps"),
        Some("Add the dock".into())
    );
    assert_eq!(plan_body("# Add the dock\n\n1. Read\n2. Write"), "1. Read\n2. Write");
    assert_eq!(plan_title(""), None);
}

#[test]
fn a_plan_offers_the_canons_four_answers_each_setting_its_mode() {
    let labels: Vec<_> = PLAN_ANSWERS.iter().map(|(label, _)| *label).collect();
    assert_eq!(
        labels,
        [
            "Yes, and use auto mode",
            "Yes, auto-accept edits",
            "Yes, manually approve edits"
        ]
    );
    let modes: Vec<_> = PLAN_ANSWERS.iter().map(|(_, mode)| *mode).collect();
    assert_eq!(
        modes,
        [
            PermissionMode::Auto,
            PermissionMode::AcceptEdits,
            PermissionMode::Default
        ]
    );
    assert_eq!(KEEP_PLANNING, "No, keep planning");
}

#[test]
fn opencode_reads_its_modes_in_claudes_words() {
    // OpenCode now has real permission modes (no settings-only row), so it takes the default words.
    assert_eq!(
        mode_words(SessionAgent::Opencode, PermissionMode::Default),
        ("Manual", "Asks before each edit and command.")
    );
}

#[test]
fn mode_hint_marks_only_picks_that_need_a_restart() {
    use super::mode_restart_hint;
    use PermissionMode::{AcceptEdits, BypassPermissions, Default, Plan};

    let hint = |started, mode| mode_restart_hint(SessionAgent::Opencode, started, mode);
    assert_eq!(
        hint(Some(AcceptEdits), BypassPermissions).as_deref(),
        Some("Stop the session to use Bypass permissions.")
    );
    assert_eq!(
        hint(Some(AcceptEdits), Default).as_deref(),
        Some("Stop the session to use Manual.")
    );
    assert_eq!(hint(None, BypassPermissions), None);
    assert_eq!(
        hint(Some(AcceptEdits), Plan).as_deref(),
        Some("Stop the session to use Plan.")
    );
    assert_eq!(
        hint(Some(BypassPermissions), Plan).as_deref(),
        Some("Stop the session to use Plan.")
    );
    assert_eq!(hint(Some(Default), Plan), None);
    assert_eq!(hint(Some(Plan), Default), None);
    assert_eq!(hint(Some(AcceptEdits), AcceptEdits), None);
    assert_eq!(
        mode_restart_hint(SessionAgent::Codex, Some(Default), BypassPermissions),
        None
    );
}

#[test]
#[cfg(feature = "grok")]
fn grok_mode_hint_uses_the_pick_label() {
    assert_eq!(
        super::mode_restart_hint(SessionAgent::Grok, Some(PermissionMode::Default), PermissionMode::Auto).as_deref(),
        Some("Stop the session to use Auto.")
    );
}

#[test]
fn modes_read_in_claudes_words_and_order() {
    let names: Vec<_> = MODES.iter().map(|(_, name, _)| *name).collect();
    assert_eq!(names, ["Manual", "Accept edits", "Plan", "Auto", "Bypass permissions"]);
    assert_eq!(
        mode_words(SessionAgent::Claude, PermissionMode::Auto),
        ("Auto", "Runs without asking. A safety check reviews each action first.")
    );
    assert_eq!(
        mode_words(SessionAgent::Claude, PermissionMode::Default),
        ("Manual", "Asks before each edit and command.")
    );
    assert_eq!(
        mode_words(SessionAgent::Claude, PermissionMode::BypassPermissions).1,
        "Never asks. Use it only in a sandbox or a virtual machine."
    );
}

#[test]
fn codex_keeps_its_own_words() {
    assert_eq!(
        mode_words(SessionAgent::Codex, PermissionMode::Default).0,
        "Ask for approval"
    );
    assert_eq!(
        mode_words(SessionAgent::Codex, PermissionMode::Auto).0,
        "Approve for me"
    );
    assert_eq!(
        mode_words(SessionAgent::Codex, PermissionMode::BypassPermissions).0,
        "Full access"
    );
}

#[test]
fn only_agents_without_auto_have_an_unavailable_mode_hint() {
    for agent in SessionAgent::ALL.iter().copied() {
        let behavior = nexus_workbench::harness::harness(agent);
        for (mode, ..) in MODES {
            let disabled = mode == PermissionMode::Auto && !behavior.offered_modes().contains(&mode);
            let hint = super::unavailable_mode_hint(agent, mode);
            assert_eq!(hint.is_some(), disabled, "{agent:?} {mode:?}");
            if disabled {
                assert_eq!(hint, behavior.no_auto_reason());
            }
        }
    }
}

#[test]
fn the_mode_tooltip_names_the_mode() {
    assert_eq!(super::mode_tip_with_shift_tab("Auto", true), "Mode · Auto · ⇧Tab");
    assert_eq!(super::mode_tip_with_shift_tab("Auto", false), "Mode · Auto");
}

#[test]
fn the_mode_chip_names_the_mode_except_bypass() {
    assert!(super::mode_chip_names(PermissionMode::Auto, false, false));
    assert!(super::mode_chip_names(PermissionMode::AcceptEdits, false, false));
    // Bypass permissions shows only its red icon.
    assert!(!super::mode_chip_names(PermissionMode::BypassPermissions, false, false));
    // The agent's default mode and a compact composer show only the icon.
    assert!(!super::mode_chip_names(PermissionMode::Auto, true, false));
    assert!(!super::mode_chip_names(PermissionMode::Auto, false, true));
}

#[test]
fn shift_tab_cycles_in_menu_order_and_skips_bypass() {
    let every = MODES.map(|(mode, ..)| mode);
    // Same order as Mod+Alt+Shift+A (`cycle::CYCLED_MODES`): Default → Auto → Accept edits → Plan.
    assert_eq!(
        next_prompt_mode(PermissionMode::Default, &every),
        Some(PermissionMode::Auto)
    );
    assert_eq!(
        next_prompt_mode(PermissionMode::Auto, &every),
        Some(PermissionMode::AcceptEdits)
    );
    assert_eq!(
        next_prompt_mode(PermissionMode::AcceptEdits, &every),
        Some(PermissionMode::Plan)
    );
    assert_eq!(
        next_prompt_mode(PermissionMode::BypassPermissions, &every),
        Some(PermissionMode::Default)
    );
    // Two offered modes.
    let pair = [PermissionMode::AcceptEdits, PermissionMode::Plan];
    assert_eq!(
        next_prompt_mode(PermissionMode::Plan, &pair),
        Some(PermissionMode::AcceptEdits)
    );
    // One mode: nothing to move to.
    assert_eq!(next_prompt_mode(PermissionMode::Plan, &[PermissionMode::Plan]), None);
}
