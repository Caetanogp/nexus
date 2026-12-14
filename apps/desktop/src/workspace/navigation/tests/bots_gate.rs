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

#[gpui_kit::test]
fn new_bot_checks_the_form_makes_the_bot_and_opens_it(cx: &mut TestAppContext) {
    use crate::workspace::overlay::OverlaySlot;
    let backend = BackendProbe::new();
    {
        let mut answers = backend.answers.lock().expect("fixture answers");
        answers.push((
            crate::gateway::Verb::Get,
            nexus_client::bots::BOTS.into(),
            json!({"bots": []}),
        ));
        answers.push((
            crate::gateway::Verb::Post,
            nexus_client::bots::BOTS.into(),
            bot_json("bot_n", "Triage", "person"),
        ));
    }
    let (workspace, cx) = fixture(cx, &backend);
    workspace.update(cx, |workspace, cx| {
        workspace.org_scope.bots = Some(cx.new(|_| Bots::default()));
        workspace.org_scope.put_account(Some(account_with_bots(true)), cx);
    });
    cx.run_until_parked();

    let form = workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_sidebar_event(&SidebarEvent::NewBot, window, cx);
        workspace.overlay.new_bot().expect("the dialog opened").entity.clone()
    });
    // A member: the company is not offered as the owner. An empty form names the field to fix and sends nothing.
    form.update(cx, |form, cx| {
        assert!(!form.company_allowed());
        form.submit(cx);
        assert_eq!(form.error(), Some(crate::models::bots_rows::NewBotError::NoName.line()));
    });
    let posts = |backend: &BackendProbe| {
        let sent = backend.sent.lock().expect("fixture sent");
        sent.iter()
            .filter(|(verb, path, _)| *verb == crate::gateway::Verb::Post && path.starts_with(nexus_client::bots::BOTS))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(posts(&backend).is_empty());

    form.update_in(cx, |form, window, cx| {
        form.prefill("Triage", "Sort new issues", window, cx);
        form.submit(cx);
    });
    cx.run_until_parked();
    let all = posts(&backend);
    let sent: Vec<_> = all
        .iter()
        .filter(|(_, path, _)| path == nexus_client::bots::BOTS)
        .collect();
    assert_eq!(sent.len(), 1);
    // The bot's page opens on its chat, which asks for the bot's one session.
    assert!(
        all.iter()
            .any(|(_, path, _)| *path == nexus_client::bot_sessions::sessions("bot_n")),
        "the chat opened"
    );
    let body = sent[0].2.clone().expect("a body");
    assert_eq!(
        (body["name"].as_str(), body["agent"].as_str()),
        (Some("Triage"), Some("claude"))
    );
    assert!(body["avatar"].is_string(), "the look is saved");
    workspace.update(cx, |workspace, cx| {
        assert!(workspace.overlay.new_bot().is_none(), "the dialog closed");
        assert!(matches!(&workspace.view, View::Bot(page) if page.read(cx).id() == "bot_n"));
    });
}
