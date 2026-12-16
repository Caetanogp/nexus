//! A bot row's "…" menu (`sidebar_bot_menu.rs`): its rows by who may change the bot, Rename in place, and Delete
//! through its confirm, with the row and the open page going once Gateway answers.

use super::*;
use crate::models::bots::Bots;
use crate::workspace::overlay::{Overlay, OverlaySlot};
use crate::workspace::rename_form::RenameTarget;
use crate::workspace::sidebar::SidebarEvent;
use crate::workspace::sidebar_bot_menu::BotMenu;
use gpui_kit::AppContext as _;
use serde_json::Value;

fn account() -> Account {
    Account::from_json(&json!({
        "tenant": {"id": "org-a", "slug": "org-a", "name": "Fixture organization", "kind": "company"},
        "user": {"id": "person-a", "name": "A", "email": "person-a@example.test"},
        "role": "member",
        "permissions": [],
        "features": {"bots": true}
    }))
    .expect("account wire fixture")
}

fn bot_json(id: &str, name: &str, owner: &str) -> Value {
    json!({
        "id": id, "kind": "custom", "name": name, "job": "Watches CI.", "ownerKind": owner, "agent": "claude",
        "runsOn": "cloud", "audience": "projects", "trust": "ask_first",
        "limits": {"runsPerHour": 20, "maxWorkers": 2}, "grants": {"merge": false, "deploy": false},
        "paused": false, "skippedCount": 0, "createdAt": "t", "updatedAt": "t"
    })
}

/// A member's window with a personal and a company bot listed, following the bots' deletes.
fn listed<'a>(cx: &'a mut TestAppContext, backend: &BackendProbe) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    {
        let mut answers = backend.answers.lock().expect("fixture answers");
        answers.push((
            crate::gateway::Verb::Get,
            nexus_client::bots::BOTS.into(),
            json!({"bots": [bot_json("bot_c", "Docs Sync", "company"), bot_json("bot_p", "CI Doctor", "person")]}),
        ));
        answers.push((
            crate::gateway::Verb::Delete,
            nexus_client::bots::one("bot_p"),
            json!({"id": "bot_p", "deleted": true}),
        ));
    }
    let (workspace, cx) = fixture(cx, backend);
    workspace.update_in(cx, |workspace, window, cx| {
        // A closed menu leaves at once: one still fading would cover the next menu's rows and take their clicks.
        cx.set_reduce_motion(true);
        let bots = cx.new(|_| Bots::default());
        // `Workspace::new` follows the model with `NEXUS_UI_BOTS=1`; the test window holds it the same way.
        BotMenu::follow_bots(&bots, window, cx).detach();
        workspace.org_scope.bots = Some(bots);
        workspace.org_scope.put_account(Some(account()), cx);
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn open_menu(workspace: &Entity<Workspace>, id: &str, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        workspace.open_overlay(Overlay::BotMenu(BotMenu {
            id: id.into(),
            confirm: false,
        }));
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
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

#[gpui_kit::test]
fn a_members_company_bot_offers_open_and_their_own_bot_rename_pause_delete(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = listed(cx, &backend);

    open_menu(&workspace, "bot_c", cx);
    assert!(cx.debug_bounds("bot-open-bot_c").is_some());
    assert!(cx.debug_bounds("bot-rename-bot_c").is_none());
    assert!(cx.debug_bounds("bot-delete-bot_c").is_none());
    click(cx, "bot-open-bot_c");
    workspace.read_with(cx, |workspace, cx| {
        assert!(workspace.overlay.bot_menu().is_none());
        assert!(matches!(&workspace.view, View::Bot(page) if page.read(cx).id() == "bot_c"));
    });

    open_menu(&workspace, "bot_p", cx);
    for selector in ["bot-rename-bot_p", "bot-pause-bot_p", "bot-delete-bot_p"] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
    }
    click(cx, "bot-rename-bot_p");
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.overlay.bot_menu().is_none());
        let target = workspace.rename.as_ref().map(|open| open.target.clone());
        assert_eq!(target, Some(RenameTarget::BotRow("bot_p".into())));
    });
}

#[gpui_kit::test]
fn delete_asks_first_then_the_bot_and_its_open_page_go(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = listed(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_sidebar_event(&SidebarEvent::OpenBot("bot_p".into()), window, cx);
    });
    cx.run_until_parked();

    open_menu(&workspace, "bot_p", cx);
    click(cx, "bot-delete-bot_p");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.overlay.bot_menu().map(|menu| menu.confirm), Some(true));
    });
    let deletes = |backend: &BackendProbe| {
        let sent = backend.sent.lock().expect("fixture sent");
        sent.iter()
            .filter(|(verb, _, _)| *verb == crate::gateway::Verb::Delete)
            .count()
    };
    assert_eq!(deletes(&backend), 0, "nothing is deleted before the confirm");

    click(cx, "bot-delete-it-bot_p");
    assert_eq!(deletes(&backend), 1);
    workspace.read_with(cx, |workspace, cx| {
        let bots = workspace.org_scope.bots.clone().expect("the bots model");
        assert!(bots.read(cx).bot("bot_p").is_none(), "the bot left the list");
        assert!(workspace.overlay.bot_menu().is_none());
        assert!(!matches!(&workspace.view, View::Bot(_)), "its page closed");
        assert!(
            workspace
                .sidebar
                .state(cx)
                .row_exits
                .frame("bot_p", std::time::Instant::now(), false)
                .is_none(),
            "its row's exit is forgotten"
        );
    });
}
