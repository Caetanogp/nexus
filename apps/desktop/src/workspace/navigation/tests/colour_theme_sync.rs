//! Theme sync off keeps the colour theme on this computer: the account is neither read nor written, this computer's
//! own choice is worn at the next launch, and turning sync on again reads the account, whose theme wins.

use super::*;
use nexus_desktop_ui::colour_theme;
use nexus_desktop_ui::colour_theme_account::{self, Account};

/// How often the window asked the account for its theme, or sent one.
fn theme_calls(backend: &BackendProbe) -> (usize, usize) {
    let calls = backend.calls.lock().unwrap();
    let count = |name: &str| calls.iter().filter(|call| **call == name).count();
    (count("load_colour_theme"), count("set_colour_theme"))
}

/// What this computer keeps as its own choice.
fn local_selected() -> Option<String> {
    crate::paths::local_colour_theme().and_then(|record| Some(record.get("selected")?.as_str()?.to_string()))
}

#[gpui_kit::test]
fn theme_sync_off_keeps_the_colour_theme_on_this_computer(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    colour_theme::force_enabled(Some(true));
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let start = theme_calls(&backend);

    // On, the default: the account is read, and a pick is sent to it.
    workspace.update(cx, |workspace, cx| {
        colour_theme_account::remember(Account::read(&json!({ "selected": "graphite", "imported": [] })));
        workspace.load_colour_theme();
        workspace.set_colour_theme("paper", cx);
    });
    assert_eq!(theme_calls(&backend), (start.0 + 1, start.1 + 1));
    assert!(crate::paths::colour_theme_sync());

    // Off: the theme worn now becomes this computer's own, and nothing more reaches the account.
    let off = theme_calls(&backend);
    workspace.update(cx, |workspace, cx| {
        workspace.set_colour_theme_sync(false, cx);
        workspace.set_colour_theme("harbor", cx);
        workspace.load_colour_theme();
    });
    assert!(!crate::paths::colour_theme_sync());
    assert_eq!(local_selected().as_deref(), Some("harbor"));
    assert_eq!(
        theme_calls(&backend),
        off,
        "sync off neither reads nor writes the account"
    );

    // The next launch wears this computer's own choice, without the account.
    colour_theme_account::remember(None);
    colour_theme::set_active(None);
    workspace.update(cx, |workspace, _| workspace.load_colour_theme());
    assert_eq!(
        colour_theme_account::known().map(|account| account.selected).as_deref(),
        Some("harbor")
    );
    assert!(colour_theme::covers(true), "harbor has dark colours");
    assert_eq!(theme_calls(&backend), off);

    // An account answer that lands while sync is off is not worn.
    workspace.update(cx, |workspace, cx| {
        workspace.colour_theme_read(Ok(json!({ "selected": "paper", "imported": [], "version": 4 })), cx);
    });
    assert_eq!(
        colour_theme_account::known().map(|account| account.selected).as_deref(),
        Some("harbor")
    );

    // On again: the account is read, and its answer wins over this computer's.
    workspace.update(cx, |workspace, cx| workspace.set_colour_theme_sync(true, cx));
    assert!(crate::paths::colour_theme_sync());
    assert_eq!(
        theme_calls(&backend),
        (off.0 + 1, off.1),
        "turning sync on reads the account, and sends nothing"
    );
    workspace.update(cx, |workspace, cx| {
        workspace.colour_theme_read(Ok(json!({ "selected": "paper", "imported": [], "version": 4 })), cx);
    });
    assert_eq!(
        colour_theme_account::known().map(|account| account.selected).as_deref(),
        Some("paper")
    );

    colour_theme::force_enabled(None);
    colour_theme::set_active(None);
    colour_theme_account::remember(None);
}
