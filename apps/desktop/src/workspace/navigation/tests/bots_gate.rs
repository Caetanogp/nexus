//! Bots show only with `NEXUS_UI_BOTS` on and bots on for the sign-in (`bots_rows::shown`). Otherwise the window
//! makes no bot call at all: the model reads the bot list only once it enters an organization (`sync_bots`).

use super::*;
use crate::models::bots::Bots;
use crate::workspace::sidebar::SidebarEvent;
use gpui_kit::AppContext as _;
use serde_json::Value;

/// The fixture's account with Gateway's `features.bots` as given.
fn account_with_bots(served: bool) -> Account {
    Account::from_json(&json!({
        "tenant": {"id": "org-a", "slug": "org-a", "name": "Fixture organization", "kind": "company"},
        "user": {"id": "person-a", "name": "A", "email": "person-a@example.test"},
        "role": "member",
        "permissions": [],
        "features": {"bots": served}
    }))
    .expect("account wire fixture")
}

fn bot_reads(backend: &BackendProbe) -> Vec<String> {
    let reads = backend.reads.lock().expect("fixture reads");
    reads
        .iter()
        .filter(|path| path.starts_with(nexus_client::bots::BOTS))
        .cloned()
        .collect()
}

#[gpui_kit::test]
fn with_the_flag_off_there_is_no_bots_model_and_no_bot_call(cx: &mut TestAppContext) {
    // The test process has no `NEXUS_UI_BOTS`: the switch is off by default.
    assert!(!crate::services::config::bots_enabled());
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    workspace.update(cx, |workspace, cx| {
        assert!(workspace.org_scope.bots.is_none());
        // Gateway serves bots to this sign-in, and still nothing reads them.
        workspace.org_scope.put_account(Some(account_with_bots(true)), cx);
    });
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        assert!(!workspace.bots_shown(cx));
        assert!(!workspace.chat_choices(cx).bots, "an @-mention goes to the chat");
    });
    assert_eq!(bot_reads(&backend), Vec::<String>::new());
}

#[gpui_kit::test]
fn with_the_flag_on_bots_follow_what_gateway_serves_the_sign_in(cx: &mut TestAppContext) {
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    // The flag on: the window holds the model, as `Workspace::new` makes it with `NEXUS_UI_BOTS=1`.
    workspace.update(cx, |workspace, cx| {
        workspace.org_scope.bots = Some(cx.new(|_| Bots::default()));
        workspace.org_scope.put_account(Some(account_with_bots(false)), cx);
    });
    cx.run_until_parked();
    // Not served: nothing shows, no error, no call.
    workspace.update(cx, |workspace, cx| {
        assert!(!workspace.bots_shown(cx));
        assert!(!workspace.chat_choices(cx).bots);
    });
    assert_eq!(bot_reads(&backend), Vec::<String>::new());

    // Served: the model enters the organization and reads its list once.
    workspace.update(cx, |workspace, cx| {
        workspace.org_scope.put_account(Some(account_with_bots(true)), cx);
    });
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        assert!(workspace.bots_shown(cx));
        assert!(workspace.chat_choices(cx).bots);
    });
    assert_eq!(bot_reads(&backend), vec![nexus_client::bots::BOTS.to_string()]);

    // Gateway turns bots off for the sign-in: the model leaves, and no further bot call goes out.
    workspace.update(cx, |workspace, cx| {
        workspace.org_scope.put_account(Some(account_with_bots(false)), cx);
    });
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| assert!(!workspace.bots_shown(cx)));
    assert_eq!(bot_reads(&backend), vec![nexus_client::bots::BOTS.to_string()]);
}

fn bot_json(id: &str, name: &str, owner: &str) -> Value {
    json!({
        "id": id, "kind": "custom", "name": name, "job": "Watches CI.", "ownerKind": owner, "agent": "claude",
        "runsOn": "cloud", "audience": "projects", "trust": "ask_first",
        "limits": {"runsPerHour": 20, "maxWorkers": 2}, "grants": {"merge": false, "deploy": false},
        "paused": false, "skippedCount": 0, "createdAt": "t", "updatedAt": "t"
    })
}

#[gpui_kit::test]
fn a_bot_row_opens_its_page_and_rows_read_their_state(cx: &mut TestAppContext) {
    let backend = BackendProbe::new();
    backend.answers.lock().expect("fixture answers").push((
        crate::gateway::Verb::Get,
        nexus_client::bots::BOTS.into(),
        json!({"bots": [bot_json("bot_c", "Docs Sync", "company"), bot_json("bot_p", "CI Doctor", "person")]}),
    ));
    let (workspace, cx) = fixture(cx, &backend);
    workspace.update(cx, |workspace, cx| {
        workspace.org_scope.bots = Some(cx.new(|_| Bots::default()));
        workspace.org_scope.put_account(Some(account_with_bots(true)), cx);
    });
    cx.run_until_parked();
    // The rows: the person's bot, then the company's, and each reads its newest runs for its state.
    workspace.update(cx, |workspace, cx| {
        let bots = workspace.org_scope.bots.clone().expect("the bots model");
        let names: Vec<String> = bots
            .read(cx)
            .sidebar()
            .bots
            .iter()
            .map(|bot| bot.name.clone())
            .collect();
        assert_eq!(names, ["CI Doctor", "Docs Sync"]);
    });
    let mut reads = bot_reads(&backend);
    reads.sort();
    let runs = |id| nexus_client::bots::runs(id, None);
    assert_eq!(
        reads,
        [nexus_client::bots::BOTS.to_string(), runs("bot_c"), runs("bot_p")]
    );

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_sidebar_event(&SidebarEvent::OpenBot("bot_p".into()), window, cx);
        assert!(matches!(&workspace.view, View::Bot(page) if page.read(cx).id() == "bot_p"));
    });

    // Bots turned off for the sign-in: the open bot page closes, and a row's click opens nothing.
    workspace.update(cx, |workspace, cx| {
        workspace.org_scope.put_account(Some(account_with_bots(false)), cx);
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(!matches!(&workspace.view, View::Bot(_)), "the bot page closed");
        workspace.on_sidebar_event(&SidebarEvent::OpenBot("bot_c".into()), window, cx);
        assert!(!matches!(&workspace.view, View::Bot(_)));
    });
}
