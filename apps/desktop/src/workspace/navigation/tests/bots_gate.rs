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
    let _agents = crate::code_run::fixture_agents(vec![]);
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
    let _agents = crate::code_run::fixture_agents(vec![]);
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
    let _agents = crate::code_run::fixture_agents(vec![]);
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
    let runs = |id| nexus_client::bots::runs(id, None, None);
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

/// Lets a fold end and draws what it left. The fold reads the real clock (`folder_motion.rs`), and a test window runs no
/// animation frames, so the sidebar is told to draw again.
fn settle_fold(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    std::thread::sleep(crate::motion::UI_LONG * 2);
    workspace.update(cx, |workspace, cx| {
        workspace.sidebar.edit(cx, |_, cx| cx.notify());
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center();
    cx.simulate_click(at, gpui_kit::Modifiers::none());
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_click_on_the_bots_head_folds_the_group_and_another_opens_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    use crate::workspace::overlay::OverlaySlot;
    use crate::workspace::sidebar_bots::FOLD;
    let _settings = crate::paths::IsolatedAppSettings::new();
    let backend = BackendProbe::new();
    backend.answers.lock().expect("fixture answers").push((
        crate::gateway::Verb::Get,
        nexus_client::bots::BOTS.into(),
        json!({"bots": [bot_json("bot_p", "CI Doctor", "person")]}),
    ));
    let (workspace, cx) = fixture(cx, &backend);
    workspace.update(cx, |workspace, cx| {
        workspace.org_scope.bots = Some(cx.new(|_| Bots::default()));
        workspace.org_scope.put_account(Some(account_with_bots(true)), cx);
    });
    cx.run_until_parked();
    settle_fold(&workspace, cx);
    let folded = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.sidebar.state(cx).folded_sections.contains(FOLD)
        })
    };
    let open_height = cx.debug_bounds("sidebar-bots").expect("the group").size.height;
    assert!(cx.debug_bounds("sidebar-bot-bot_p").is_some());

    click(cx, "sidebar-bots-head");
    assert!(folded(cx), "the click folds it");
    workspace.read_with(cx, |workspace, cx| {
        let fold = workspace.sidebar.state(cx).section_fold_motion[FOLD];
        assert!(fold.moving(), "its rows fold over time, as a section's do");
    });
    settle_fold(&workspace, cx);
    assert!(cx.debug_bounds("sidebar-bot-bot_p").is_none(), "its rows fold away");
    assert!(cx.debug_bounds("sidebar-bots").expect("the head stays").size.height < open_height);
    assert!(
        nexus_desktop_sidebar::folds::Folds::load().sections.contains(FOLD),
        "the next start finds it folded"
    );

    click(cx, "sidebar-bots-head");
    assert!(!folded(cx), "another click opens it");
    settle_fold(&workspace, cx);
    assert!(cx.debug_bounds("sidebar-bot-bot_p").is_some(), "its rows are back");
    assert_eq!(
        cx.debug_bounds("sidebar-bots").expect("the group").size.height,
        open_height
    );

    click(cx, "sidebar-new-bot");
    assert!(!folded(cx), "+ does not fold the group");
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.overlay.new_bot().is_some(), "+ opens New bot");
    });
}

/// The New bot dialog sits in the middle of the window, on both axes.
#[gpui_kit::test]
fn new_bot_dialog_is_centered_in_the_window(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    backend.answers.lock().expect("fixture answers").push((
        crate::gateway::Verb::Get,
        nexus_client::bots::BOTS.into(),
        json!({"bots": []}),
    ));
    let (workspace, cx) = fixture(cx, &backend);
    workspace.update(cx, |workspace, cx| {
        workspace.org_scope.bots = Some(cx.new(|_| Bots::default()));
        workspace.org_scope.put_account(Some(account_with_bots(true)), cx);
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_sidebar_event(&SidebarEvent::NewBot, window, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let viewport = cx.update(|window, _| window.viewport_size());
    let dialog = cx.debug_bounds("new-bot-dialog").expect("the dialog is drawn");
    let center = dialog.center();
    let (x, y) = (f32::from(center.x), f32::from(center.y));
    let (want_x, want_y) = (f32::from(viewport.width) / 2., f32::from(viewport.height) / 2.);
    assert!(
        (x - want_x).abs() <= 1.,
        "centered across: {x} vs {want_x} ({dialog:?})"
    );
    assert!((y - want_y).abs() <= 1., "centered down: {y} vs {want_y} ({dialog:?})");
    assert!(
        dialog.size.height <= viewport.height * 0.9 + px(1.),
        "it keeps within the column: {dialog:?}"
    );
}

/// The New bot dialog draws on a deferred layer of its own; its menus open over it, and their rows take the click.
#[gpui_kit::test]
fn new_bot_selects_and_add_menu_open_over_the_dialog(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    use crate::workspace::overlay::OverlaySlot;
    let backend = BackendProbe::new();
    backend.answers.lock().expect("fixture answers").push((
        crate::gateway::Verb::Get,
        nexus_client::bots::BOTS.into(),
        json!({"bots": []}),
    ));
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
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    draw(cx);

    // Coding agent: the menu opens, and a press on Codex picks it and closes the menu.
    click(cx, "new-bot-agent");
    draw(cx);
    assert!(form.read_with(cx, |form, _| form.panel_open()), "the select opened");
    assert!(cx.debug_bounds("new-bot-agent-1").is_some(), "its menu is drawn");
    click(cx, "new-bot-agent-1");
    draw(cx);
    form.read_with(cx, |form, cx| {
        assert_eq!(form.draft(cx).agent, "codex");
        assert!(!form.panel_open(), "a pick closes it");
    });

    // Add: its menu opens, and a press on Slack channel opens that trigger's form.
    click(cx, "new-bot-add-trigger");
    draw(cx);
    assert!(form.read_with(cx, |form, _| form.panel_open()), "the Add menu opened");
    click(cx, "new-bot-add-Slack channel");
    draw(cx);
    assert!(
        cx.debug_bounds("new-bot-add-Slack channel").is_none(),
        "the menu closed"
    );
    form.read_with(cx, |form, _| assert!(form.panel_open(), "the trigger form is open"));
}

#[gpui_kit::test]
fn new_bot_checks_the_form_makes_the_bot_and_opens_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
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

#[gpui_kit::test]
fn the_nexus_row_hides_while_bots_show(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let serve = |served: bool, cx: &mut VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.org_scope.put_account(Some(account_with_bots(served)), cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    workspace.update(cx, |workspace, cx| {
        workspace.agent = true;
        workspace.org_scope.bots = Some(cx.new(|_| Bots::default()));
    });

    // The flag on, and bots not served to the sign-in: the window shows no bots, so Nexus keeps its row.
    serve(false, cx);
    assert!(cx.debug_bounds("sidebar-bots").is_none());
    assert!(cx.debug_bounds("your-agent").is_some());

    serve(true, cx);
    assert!(cx.debug_bounds("sidebar-bots").is_some());
    assert!(cx.debug_bounds("your-agent").is_none(), "Nexus has no row");
    workspace.read_with(cx, |workspace, _| {
        assert!(
            workspace.assistant_available(),
            "its shortcut and the palette still open it"
        );
    });

    serve(false, cx);
    assert!(cx.debug_bounds("your-agent").is_some(), "its row is back with bots off");
}
