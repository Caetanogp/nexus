//! Headless model picker tests with isolated settings and no agent processes.

use super::{CodeForm, LaunchMenu, LaunchRow, PanelPick};
use crate::model::ModelChoice;
use crate::workspace::code_dock::Menu;
use crate::workspace::harness::RemoteHarness;
use crate::workspace::overlay::{Overlay, OverlaySlot};
use crate::workspace::runs::{Runs, Source};
use crate::workspace::{Auth, View, Workspace, machine_source::MachineSource};
use futures::channel::oneshot;
use gpui_kit::{Entity, Focusable, Keystroke, TestAppContext, VisualTestContext};
use nexus_workbench::{
    api::AgentInfo,
    event::{Effort, PermissionMode, SessionAgent, Via},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[path = "model_picker_update_tests.rs"]
mod updates;

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    // An in-process fake, not `Gateway::for_view_test`: that one sends real requests from the Code runtime's
    // thread, and their answers wake GPUI from that thread, which fails the test at random.
    let gateway = crate::workspace::navigation::test_backend::BackendProbe::new();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        // Native file watchers can wake GPUI from an OS thread when other store tests write.
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace
    });
    workspace.update_in(cx, |workspace, _, _| {
        workspace.code_form = CodeForm::default();
        workspace.code_form.org = None;
        workspace.auth = Auth::SignedIn;
        workspace.view = View::Chat;
        workspace.models = vec![
            chat_model("openai/gpt-5", "openai", true, false),
            chat_model("anthropic/claude-5", "anthropic", true, false),
            chat_model("openai/gpt-6", "openai", false, false),
            chat_model("openai/gpt-7", "openai", true, true),
        ];
        workspace.code_agents = vec![
            agent(SessionAgent::Claude, &["sonnet", "opus"]),
            agent(SessionAgent::Codex, &["gpt-5", "gpt-6"]),
        ];
    });
    (workspace, cx)
}

fn chat_model(id: &str, maker: &str, usable: bool, off: bool) -> ModelChoice {
    ModelChoice {
        id: id.into(),
        name: id.into(),
        maker: maker.into(),
        hint: None,
        usable,
        off,
        output_usd: None,
    }
}

fn agent(agent: SessionAgent, models: &[&str]) -> AgentInfo {
    AgentInfo {
        agent,
        path: Some(format!("/fixture/{}", agent.as_str())),
        version: None,
        problem: None,
        models: Some(
            models
                .iter()
                .map(|id| nexus_workbench::agent_models::Model {
                    id: (*id).into(),
                    name: (*id).into(),
                    synthetic_default: false,
                    resolved_id: None,
                    fast: false,
                    efforts: Vec::new(),
                })
                .collect(),
        ),
    }
}

fn codex_effort_catalog() -> AgentInfo {
    let mut info = agent(SessionAgent::Codex, &["wide", "narrow", "plain"]);
    let models = info.models.as_mut().unwrap();
    models[0].efforts = vec![Effort::Low, Effort::Medium, Effort::High, Effort::Xhigh];
    models[1].efforts = vec![Effort::Low, Effort::Medium, Effort::High];
    info
}

#[gpui_kit::test]
fn code_picks_switch_agents_and_keep_supported_effort_for_default(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.code_agents[1].models.as_mut().unwrap()[0].efforts = vec![Effort::High];
        workspace.code_form.agent = SessionAgent::Claude;
        workspace.code_form.model = Some("sonnet".into());
        workspace.code_form.effort = Some(Effort::High);
        workspace.code_form.remember();
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        // Default, then Auto, then the agent's models: the cursor starts on the saved model.
        assert_eq!(workspace.composer.state(cx).picker.cursor, 2);
        assert_eq!(
            workspace.launch_rows(cx)[1].model.as_deref(),
            Some(crate::workspace::code_picker::AUTO)
        );
        assert_eq!(
            workspace.launch_rows(cx)[workspace.composer.state(cx).picker.cursor]
                .model
                .as_deref(),
            Some("sonnet")
        );
        workspace
            .composer
            .edit(cx, |composer, _| composer.picker.query = "gpt-5".into());
        let row = LaunchRow {
            agent: SessionAgent::Codex,
            model: Some("gpt-5".into()),
        };
        workspace.pick_model_row(row.clone(), window, cx);
        assert_eq!(workspace.code_form.agent, SessionAgent::Codex);
        assert_eq!(workspace.code_form.model.as_deref(), Some("gpt-5"));
        assert_eq!(workspace.code_form.effort, None);
        assert_eq!(workspace.overlay.launch_menu(), None);
        assert!(workspace.composer.text.read(cx).focus_handle(cx).is_focused(window));
        workspace.code_form.effort = Some(Effort::High);
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.pick_model_row(row, window, cx);
        assert_eq!(workspace.code_form.effort, Some(Effort::High));
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.composer.edit(cx, |composer, _| composer.picker.query.clear());
        workspace.pick_model_row(
            LaunchRow {
                agent: SessionAgent::Codex,
                model: None,
            },
            window,
            cx,
        );
        assert_eq!(workspace.code_form.effort, Some(Effort::High));
        assert_eq!(workspace.code_form.model, None);
    });
}

/// The panel's state machine on the real window (`panel_state.rs`): a click uses the model and the panel stays open
/// on it, the arrows only preview, and Esc steps back to the model in use before it closes.
#[gpui_kit::test]
fn a_click_keeps_the_panel_open_the_arrows_preview_and_escape_steps_back(cx: &mut TestAppContext) {
    use nexus_desktop_new_session::panel_state::PanelEvent;
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.code_form.agent = SessionAgent::Claude;
        workspace.code_form.model = Some("sonnet".into());
        workspace.code_form.remember();
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        let rows = workspace.launch_rows(cx);
        let at = |model: &str| {
            rows.iter()
                .position(|row| row.agent == SessionAgent::Claude && row.model.as_deref() == Some(model))
                .unwrap_or_else(|| panic!("no {model} row"))
        };
        let (sonnet, opus) = (at("sonnet"), at("opus"));
        assert_eq!(
            workspace.composer.state(cx).picker.cursor,
            sonnet,
            "the pane opens on the model in use"
        );

        workspace.run_panel_event(PanelEvent::Click(opus), window, cx);
        assert_eq!(workspace.code_form.model.as_deref(), Some("opus"));
        assert_eq!(
            workspace.overlay.launch_menu(),
            Some(LaunchMenu::Model),
            "a click keeps the panel open"
        );
        assert_eq!(workspace.composer.state(cx).picker.cursor, opus);

        workspace.run_panel_event(PanelEvent::Step { down: false }, window, cx);
        assert_ne!(workspace.composer.state(cx).picker.cursor, opus);
        assert_eq!(
            workspace.code_form.model.as_deref(),
            Some("opus"),
            "the arrows use nothing"
        );

        workspace.run_panel_event(PanelEvent::Escape, window, cx);
        assert_eq!(
            workspace.composer.state(cx).picker.cursor,
            opus,
            "Esc goes back to the model in use"
        );
        assert_eq!(workspace.overlay.launch_menu(), Some(LaunchMenu::Model));
        workspace.run_panel_event(PanelEvent::Escape, window, cx);
        assert_eq!(workspace.overlay.launch_menu(), None, "Esc on it closes");

        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        workspace.run_panel_event(PanelEvent::DoubleClick(sonnet), window, cx);
        assert_eq!(workspace.code_form.model.as_deref(), Some("sonnet"));
        assert_eq!(workspace.overlay.launch_menu(), None, "a double click uses and closes");
    });
}

#[gpui_kit::test]
fn code_search_empty_results_stale_rows_and_missing_agents_cannot_commit(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        workspace
            .composer
            .edit(cx, |composer, _| composer.picker.query = "no matching model".into());
        assert!(workspace.launch_rows(cx).is_empty());
        workspace.on_keystroke(&Keystroke::parse("enter").unwrap(), window, cx);
        assert_eq!(workspace.overlay.launch_menu(), Some(LaunchMenu::Model));
        assert_eq!(workspace.code_form.agent, SessionAgent::Claude);
        assert_eq!(workspace.code_form.model, None);
        workspace.pick_model_row(
            LaunchRow {
                agent: SessionAgent::Codex,
                model: Some("gpt-5".into()),
            },
            window,
            cx,
        );
        assert_eq!(
            workspace.code_form.agent,
            SessionAgent::Claude,
            "a stale click cannot activate hidden search results"
        );
        workspace.composer.edit(cx, |composer, _| composer.picker.query.clear());
        workspace.pick_model_row(
            LaunchRow {
                agent: SessionAgent::Claude,
                model: Some("removed".into()),
            },
            window,
            cx,
        );
        assert_eq!(workspace.code_form.model, None);
        workspace.code_agents.clear();
        workspace.pick_model_row(
            LaunchRow {
                agent: SessionAgent::Codex,
                model: None,
            },
            window,
            cx,
        );
        assert_eq!(workspace.code_form.agent, SessionAgent::Claude);
        assert_eq!(workspace.overlay.launch_menu(), Some(LaunchMenu::Model));
        workspace.dismiss_code_model_menu(window, cx);
        assert_eq!(workspace.overlay.launch_menu(), None);
        assert!(workspace.composer.text.read(cx).focus_handle(cx).is_focused(window));
    });
}

#[gpui_kit::test]
fn dismissed_code_picker_rejects_an_old_click(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.pick_model_row(
            LaunchRow {
                agent: SessionAgent::Codex,
                model: Some("gpt-5".into()),
            },
            window,
            cx,
        );
        assert_eq!(workspace.overlay.launch_menu(), None);
        assert_eq!(workspace.code_form.agent, SessionAgent::Claude);
        assert_eq!(workspace.code_form.model, None);
    });
}

#[gpui_kit::test]
fn favorites_removal_reconciles_the_actual_picker_cursor(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        let first = LaunchRow {
            agent: SessionAgent::Claude,
            model: Some("sonnet".into()),
        };
        let last = LaunchRow {
            agent: SessionAgent::Codex,
            model: Some("gpt-5".into()),
        };
        workspace.code_form.toggle_favorite(&first);
        workspace.code_form.toggle_favorite(&last);
        workspace.prepare_model_search(window, cx);
        // Calm: only the favorites, then "More models".
        assert!(workspace.launch_panel(cx).calm);
        assert_eq!(workspace.launch_rows(cx), [first.clone(), last.clone()]);
        workspace.sync_model_rows(cx);
        workspace.composer.edit(cx, |composer, _| composer.picker.cursor = 2);
        assert!(workspace.cursor_on_all_models(cx));
        workspace.on_keystroke(&Keystroke::parse("enter").unwrap(), window, cx);
        assert!(!workspace.launch_panel(cx).calm);
        // Browsing: favorites list first, and each shows once.
        assert_eq!(workspace.launch_panel(cx).starred, 2);
        assert_eq!(workspace.launch_rows(cx)[..2], [first.clone(), last.clone()]);
        assert_eq!(workspace.launch_rows(cx).iter().filter(|row| **row == last).count(), 1);
        workspace.sync_model_rows(cx);
        workspace.composer.edit(cx, |composer, _| composer.picker.cursor = 1);
        workspace.code_form.toggle_favorite(&last);
        workspace.sync_model_rows(cx);
        // Unstarred, the row moves back under its agent, and the cursor follows it.
        assert_eq!(workspace.launch_panel(cx).starred, 1);
        assert_eq!(
            workspace.launch_rows(cx)[workspace.composer.state(cx).picker.cursor],
            last
        );
        workspace.on_keystroke(&Keystroke::parse("enter").unwrap(), window, cx);
        assert_eq!(workspace.code_form.model.as_deref(), Some("gpt-5"));
        assert_eq!(workspace.overlay.launch_menu(), None);
    });
}

/// The catalog landing while the model menu is open keeps the cursor on the picked row: the menu reconciles it as it
/// draws, and the Workspace's own frame does not.
#[gpui_kit::test]
fn the_open_menu_restores_the_picked_row_when_the_catalog_lands(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let catalog = workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.code_form.agent = SessionAgent::Claude;
        workspace.code_form.model = Some("opus".into());
        let catalog = std::mem::take(&mut workspace.code_agents);
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        cx.notify();
        catalog
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(workspace.composer.state(cx).picker.cursor, 0);
        workspace.code_agents = catalog;
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    workspace.update_in(cx, |workspace, _, cx| {
        let cursor = workspace.composer.state(cx).picker.cursor;
        assert_eq!(cursor, 3, "the drawn menu restores the saved model");
        assert_eq!(workspace.launch_rows(cx)[cursor].model.as_deref(), Some("opus"));
    });
}

#[gpui_kit::test]
fn code_open_waits_for_the_catalog_before_restoring_the_picked_row(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.code_form.agent = SessionAgent::Claude;
        workspace.code_form.model = Some("opus".into());
        let catalog = std::mem::take(&mut workspace.code_agents);
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        workspace.sync_model_rows(cx);
        assert!(workspace.launch_rows(cx).is_empty());
        assert_eq!(workspace.composer.state(cx).picker.cursor, 0);
        workspace.code_agents = catalog;
        workspace.sync_model_rows(cx);
        assert_eq!(
            workspace.composer.state(cx).picker.cursor,
            3,
            "ready catalog restores the saved model, not Default or Auto"
        );
        assert_eq!(
            workspace.launch_rows(cx)[workspace.composer.state(cx).picker.cursor]
                .model
                .as_deref(),
            Some("opus")
        );
    });
}

#[gpui_kit::test]
fn an_existing_code_session_offers_both_agents_without_applying_an_unconfirmed_switch(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        // Without a dedicated default entry, the agent's first model names its Default row.
        workspace.code_agents = vec![
            agent(SessionAgent::Claude, &["opus", "sonnet"]),
            agent(SessionAgent::Codex, &["gpt-5", "gpt-6"]),
        ];
        let thread = serde_json::from_value(serde_json::json!({
            "id": "picker-session", "projectId": "local-project", "title": "Fixture", "agent": "claude",
            "model": "sonnet", "permissionMode": "default", "effort": "high", "via": "nexus",
            "status": "idle", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
            "contextWindow": null, "createdAt": 0, "updatedAt": 1, "archived": false,
        }))
        .expect("fixture thread");
        workspace.code_list.archived = vec![crate::code::CodeSession::of(thread)];
        workspace.projects = vec![crate::code::CodeProject {
            id: "unrelated-remote-project".into(),
            name: "Remote fixture".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: Vec::new(),
            machine: Some("disconnected-fixture".into()),
            added_at: 0,
            empty_workspace: false,
        }];
        workspace.code_form.project = Some("unrelated-remote-project".into());
        let mut view = crate::workspace::code_view::new_code_view("picker-session".into(), window, cx);
        view.dock.menu = Some(crate::workspace::code_dock::Menu::Model);
        workspace.view = View::Code(view);
        workspace.prepare_model_search(window, cx);
        assert!(
            !workspace.picker_harness_waiting(),
            "the local session ignores the new form's remote target"
        );
        let rows = workspace.launch_rows(cx);
        assert_eq!(rows.len(), 6);
        assert!(rows.iter().any(|row| row.agent == SessionAgent::Claude));
        assert!(rows.iter().any(|row| row.agent == SessionAgent::Codex));
        workspace
            .composer
            .edit(cx, |composer, _| composer.picker.query = "SONNET".into());
        assert_eq!(
            workspace.launch_rows(cx),
            [LaunchRow {
                agent: SessionAgent::Claude,
                model: Some("sonnet".into())
            }]
        );
        workspace.pick_model_row(
            LaunchRow {
                agent: SessionAgent::Codex,
                model: Some("gpt-5".into()),
            },
            window,
            cx,
        );
        let session = workspace.code_session().expect("session stays open");
        assert_eq!(session.agent, SessionAgent::Claude);
        assert_eq!(session.model.as_deref(), Some("sonnet"));
        assert_eq!(session.effort, Some(Effort::High));
        assert!(
            workspace.session_pick().is_some(),
            "invalid selection leaves the menu open"
        );
        workspace.code_list.archived[0].machine = Some("disconnected-session-fixture".into());
        assert!(
            workspace.launch_rows(cx).is_empty(),
            "an unknown remote cannot borrow the local catalog"
        );
        workspace.pick_model_row(
            LaunchRow {
                agent: SessionAgent::Claude,
                model: Some("opus".into()),
            },
            window,
            cx,
        );
        assert_eq!(workspace.code_list.archived[0].model.as_deref(), Some("sonnet"));
        workspace.code_list.archived[0].machine = None;
        assert_eq!(
            workspace.launch_rows(cx).len(),
            1,
            "local catalog returns with the original session context"
        );
        workspace.dismiss_code_model_menu(window, cx);
        assert!(workspace.session_pick().is_none());
        assert!(workspace.composer.text.read(cx).focus_handle(cx).is_focused(window));
        if let View::Code(view) = &mut workspace.view {
            view.dock.menu = Some(crate::workspace::code_dock::Menu::Model);
        }
        workspace.code_list.archived.clear();
        assert!(
            workspace.launch_rows(cx).is_empty(),
            "a missing session summary is not a new-session picker"
        );
        workspace.pick_model_row(
            LaunchRow {
                agent: SessionAgent::Codex,
                model: Some("gpt-5".into()),
            },
            window,
            cx,
        );
        assert_eq!(workspace.code_form.agent, SessionAgent::Claude);
        assert_eq!(workspace.code_form.model, None);
        workspace.on_keystroke(&Keystroke::parse("escape").unwrap(), window, cx);
        let View::Code(view) = &workspace.view else {
            panic!("the session view stays open")
        };
        assert_eq!(
            view.dock.menu, None,
            "Escape closes even after the session summary disappears"
        );
        assert!(workspace.composer.text.read(cx).focus_handle(cx).is_focused(window));
    });
}

#[gpui_kit::test]
fn session_picker_lists_only_agents_its_session_can_switch_to(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.code_agents = vec![
            agent(SessionAgent::Claude, &["opus"]),
            agent(SessionAgent::Codex, &["gpt-5"]),
            agent(SessionAgent::Antigravity, &["gemini-3.8-flash"]),
        ];
        let session = |id: &str, agent: &str, model: &str, via: &str| {
            crate::code::CodeSession::of(
                serde_json::from_value(serde_json::json!({
                    "id": id, "projectId": "local-project", "title": "Fixture", "agent": agent, "model": model,
                    "permissionMode": "default", "effort": null, "via": via, "status": "idle", "costUsd": 0.0,
                    "nexusSessions": [], "contextTokens": null, "contextWindow": null, "createdAt": 0,
                    "updatedAt": 1, "archived": false,
                }))
                .expect("fixture thread"),
            )
        };
        workspace.code_list.archived = vec![
            session("claude-session", "claude", "opus", "nexus"),
            session("agy-session", "antigravity", "gemini-3.8-flash", "subscription"),
        ];
        // New session's form points at a remote project, where Antigravity is not offered. The open local sessions
        // must not read it.
        workspace.projects = vec![crate::code::CodeProject {
            id: "unrelated-remote-project".into(),
            name: "Remote fixture".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: Vec::new(),
            machine: Some("disconnected-fixture".into()),
            added_at: 0,
            empty_workspace: false,
        }];
        workspace.code_form.project = Some("unrelated-remote-project".into());
        let mut listed = |id: &str, window: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Workspace>| {
            let mut view = crate::workspace::code_view::new_code_view(id.into(), window, cx);
            view.dock.menu = Some(crate::workspace::code_dock::Menu::Model);
            workspace.view = View::Code(view);
            workspace.prepare_model_search(window, cx);
            let mut agents: Vec<SessionAgent> = Vec::new();
            for row in workspace.launch_rows(cx) {
                if !agents.contains(&row.agent) {
                    agents.push(row.agent);
                }
            }
            agents
        };
        // Claude Code switches to Codex only: agy's rows would fail after the confirmation.
        assert_eq!(
            listed("claude-session", window, cx),
            [SessionAgent::Claude, SessionAgent::Codex]
        );
        // An agy session switches to no agent, and keeps its own models.
        assert_eq!(listed("agy-session", window, cx), [SessionAgent::Antigravity]);
    });
}

#[gpui_kit::test]
fn a_favorite_shortcut_picks_the_row_its_badge_is_on(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        let removed = LaunchRow {
            agent: SessionAgent::Claude,
            model: Some("removed".into()),
        };
        let kept = LaunchRow {
            agent: SessionAgent::Codex,
            model: Some("gpt-5".into()),
        };
        workspace.code_form.toggle_favorite(&removed);
        workspace.code_form.toggle_favorite(&kept);
        workspace.prepare_model_search(window, cx);
        // The removed favorite is not listed, so the kept one is first and badged 1.
        assert_eq!(workspace.launch_panel(cx).starred, 1);
        assert_eq!(workspace.launch_rows(cx)[0], kept);
        let key = if cfg!(target_os = "macos") { "cmd-1" } else { "ctrl-1" };
        workspace.on_keystroke(&Keystroke::parse(key).unwrap(), window, cx);
        assert_eq!(workspace.code_form.agent, SessionAgent::Codex);
        assert_eq!(workspace.code_form.model.as_deref(), Some("gpt-5"));
        assert_eq!(workspace.overlay.launch_menu(), None);
    });
}

#[gpui_kit::test]
fn a_bare_digit_picks_a_pinned_model_only_while_the_search_is_empty(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        let pinned = LaunchRow {
            agent: SessionAgent::Codex,
            model: Some("gpt-5".into()),
        };
        workspace.code_form.toggle_favorite(&pinned);
        workspace.prepare_model_search(window, cx);
        // Once something is typed, a digit is search text ("5.5"), so nothing is picked.
        workspace
            .composer
            .edit(cx, |composer, _| composer.picker.query = "gpt".into());
        workspace.on_keystroke(&Keystroke::parse("1").unwrap(), window, cx);
        assert_eq!(workspace.overlay.launch_menu(), Some(LaunchMenu::Model));
        assert_ne!(workspace.code_form.model.as_deref(), Some("gpt-5"));
        // With an empty search, a digit with no pinned model there picks nothing, and 1 picks the first.
        workspace.composer.edit(cx, |composer, _| composer.picker.query.clear());
        workspace.on_keystroke(&Keystroke::parse("2").unwrap(), window, cx);
        assert_eq!(workspace.overlay.launch_menu(), Some(LaunchMenu::Model));
        workspace.on_keystroke(&Keystroke::parse("1").unwrap(), window, cx);
        assert_eq!(workspace.code_form.agent, SessionAgent::Codex);
        assert_eq!(workspace.code_form.model.as_deref(), Some("gpt-5"));
        assert_eq!(workspace.overlay.launch_menu(), None);
    });
}

#[gpui_kit::test]
fn mod_enter_pins_the_highlighted_model_and_again_unpins_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        workspace.sync_model_rows(cx);
        workspace.composer.edit(cx, |composer, _| composer.picker.cursor = 1);
        let row = workspace.launch_rows(cx)[1].clone();
        let picked = workspace.code_form.model.clone();
        let key = Keystroke::parse(if cfg!(target_os = "macos") {
            "cmd-enter"
        } else {
            "ctrl-enter"
        })
        .unwrap();
        workspace.on_keystroke(&key, window, cx);
        // Pinned, not picked: the panel stays open and the cursor follows the model to the top.
        assert_eq!(workspace.code_form.favorites(), [row.clone()]);
        assert_eq!(workspace.code_form.model, picked);
        assert_eq!(workspace.overlay.launch_menu(), Some(LaunchMenu::Model));
        // The redraw syncs the rows (`render_sync.rs`).
        workspace.sync_model_rows(cx);
        assert_eq!(
            workspace.launch_rows(cx)[workspace.composer.state(cx).picker.cursor],
            row
        );
        workspace.on_keystroke(&key, window, cx);
        assert!(workspace.code_form.favorites().is_empty());
    });
}

#[test]
fn pinned_holds_nine_models_and_refuses_a_tenth() {
    let mut form = CodeForm::default();
    form.org = None;
    let row = |n: usize| LaunchRow {
        agent: SessionAgent::Claude,
        model: Some(format!("model-{n}")),
    };
    for n in 0..9 {
        assert!(form.toggle_favorite(&row(n)));
    }
    assert!(form.pins_full());
    assert!(!form.toggle_favorite(&row(9)));
    assert_eq!(form.favorites().len(), 9);
    // A full Pinned still unpins, and that frees a place.
    assert!(form.toggle_favorite(&row(0)));
    assert!(form.toggle_favorite(&row(9)));
    assert_eq!(form.favorites().last(), Some(&row(9)));
}

#[gpui_kit::test]
fn digits_on_the_chats_panel_set_the_chats_model(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let pinned = LaunchRow {
            agent: SessionAgent::Nexus,
            model: Some("anthropic/claude-5".into()),
        };
        workspace.code_form.toggle_favorite(&pinned);
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        workspace.on_keystroke(&Keystroke::parse("1").unwrap(), window, cx);
        assert_eq!(
            workspace.model.as_ref().map(|model| model.id.as_str()),
            Some("anthropic/claude-5")
        );
        assert_eq!(workspace.overlay.launch_menu(), None);
        // 0 is Auto: the chat's model clears.
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        workspace.on_keystroke(&Keystroke::parse("0").unwrap(), window, cx);
        assert!(workspace.model.is_none());
        assert_eq!(workspace.overlay.launch_menu(), None);
    });
}

#[gpui_kit::test]
fn saved_server_model_selection_controls_send_and_catalog_picks_clear_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.auth = Auth::Local;
        workspace.view = View::NewCode;
        workspace.code_form.local_subscription = true;
        workspace.composer.edit(cx, |composer, _| composer.empty = false);
        workspace.code_agents = vec![agent(SessionAgent::Opencode, &["zai/glm-5.3"])];
        let id = nexus_workbench::provider::InstanceId::new("server:test".into());
        workspace.code_form.agent = SessionAgent::Opencode;
        workspace.code_form.provider = Some(id.clone());
        workspace.code_form.providers = vec![super::LocalProviderChoice {
            id,
            name: "Server".into(),
            agents: vec![SessionAgent::Opencode],
            server_models: Some(vec![]),
        }];
        assert!(!workspace.composer_send_enabled(cx), "server with no models");
        workspace.code_form.providers[0].server_models = Some(vec!["team/model".into(), "team/other".into()]);
        assert!(!workspace.composer_send_enabled(cx), "server model has not been picked");
        workspace.code_form.pick_server_model("team/model", &[]);
        assert!(workspace.composer_send_enabled(cx), "a saved model is picked");

        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.pick_model_row(
            LaunchRow {
                agent: SessionAgent::Opencode,
                model: Some("zai/glm-5.3".into()),
            },
            window,
            cx,
        );
        // Servers serve only OpenCode, which runs local sessions only where `nexus_agents` lists it (macOS and Linux).
        // Elsewhere the picker does not offer its rows, so the pick changes nothing.
        if SessionAgent::Opencode.supported_on_current_platform() {
            assert!(workspace.code_form.provider.is_none());
            assert_eq!(workspace.code_form.model.as_deref(), Some("zai/glm-5.3"));
            assert!(!workspace.composer_send_enabled(cx), "no saved provider for this agent");
        } else {
            assert!(
                workspace.code_form.provider.is_some(),
                "a row this system cannot run is not picked"
            );
            assert!(workspace.composer_send_enabled(cx), "the saved model stays picked");
        }
    });
}

#[gpui_kit::test]
fn permissions_on_a_highlighted_row_picks_that_row_for_a_new_session(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.code_form.agent = SessionAgent::Claude;
        workspace.code_form.model = Some("sonnet".into());
        workspace.code_form.remember();
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        let codex = LaunchRow {
            agent: SessionAgent::Codex,
            model: Some("gpt-5".into()),
        };
        workspace.pick_panel_mode(codex, PermissionMode::BypassPermissions, cx);
        assert_eq!(workspace.code_form.agent, SessionAgent::Codex);
        assert_eq!(workspace.code_form.model.as_deref(), Some("gpt-5"));
        assert_eq!(workspace.code_form.mode, PermissionMode::BypassPermissions);
        assert_eq!(
            workspace.overlay.launch_menu(),
            Some(LaunchMenu::Model),
            "the panel stays open"
        );
    });
}

#[gpui_kit::test]
fn permissions_keep_an_open_sessions_model_and_reasoning_moves_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.code_agents = vec![
            agent(SessionAgent::Claude, &["opus", "sonnet"]),
            agent(SessionAgent::Codex, &["gpt-5", "gpt-6"]),
        ];
        workspace.code_agents[0].models.as_mut().unwrap()[0].efforts = vec![Effort::Low];
        workspace.code_agents[1].models.as_mut().unwrap()[0].efforts = vec![Effort::High];
        let thread = serde_json::from_value(serde_json::json!({
            "id": "panel-session", "projectId": "local-project", "title": "Fixture", "agent": "claude",
            "model": "sonnet", "permissionMode": "default", "effort": "high", "via": "nexus",
            "status": "idle", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
            "contextWindow": null, "createdAt": 0, "updatedAt": 1, "archived": false,
        }))
        .expect("fixture thread");
        workspace.code_list.archived = vec![crate::code::CodeSession::of(thread)];
        let mut view = crate::workspace::code_view::new_code_view("panel-session".into(), window, cx);
        view.dock.menu = Some(crate::workspace::code_dock::Menu::Model);
        workspace.view = View::Code(view);
        workspace.prepare_model_search(window, cx);
        // The session's own model: the mode goes alone.
        let sonnet = LaunchRow {
            agent: SessionAgent::Claude,
            model: Some("sonnet".into()),
        };
        assert_eq!(workspace.panel_session_model(&sonnet), None);
        let opus = LaunchRow {
            agent: SessionAgent::Claude,
            model: Some("opus".into()),
        };
        assert_eq!(workspace.panel_session_model(&opus), Some(Some("opus".into())));
        assert_eq!(
            workspace.panel_session_effort(&opus, Some(Effort::Low)),
            Some(Effort::Low)
        );
        let codex = LaunchRow {
            agent: SessionAgent::Codex,
            model: Some("gpt-5".into()),
        };
        assert_eq!(workspace.panel_session_effort(&codex, Some(Effort::High)), None);
        // Permissions on it: the mode is the session's, so it goes alone and the model stays.
        assert_eq!(
            workspace.panel_session_update(&opus, PanelPick::Mode(PermissionMode::Plan)),
            (None, None, Some(PermissionMode::Plan))
        );
        // A Reasoning level is that row's model's: the session moves to it with that level.
        assert_eq!(
            workspace.panel_session_update(&opus, PanelPick::Effort(Some(Effort::Low))),
            (Some(Some("opus".into())), Some(Some(Effort::Low)), None)
        );
        assert_eq!(
            workspace.panel_session_update(&sonnet, PanelPick::Effort(Some(Effort::Low))),
            (None, Some(Some(Effort::Low)), None)
        );
    });
}

/// The Reasoning on-state of an unpicked row is the effort picking it would keep: its agent's saved one.
#[gpui_kit::test]
fn reasoning_for_an_unpicked_row_shows_what_picking_it_keeps(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.code_agents[0].models.as_mut().unwrap()[0].efforts = vec![Effort::High];
        workspace.code_agents[1] = codex_effort_catalog();
        workspace.code_form.agent = SessionAgent::Codex;
        workspace.code_form.model = Some("wide".into());
        workspace.code_form.effort = Some(Effort::Low);
        workspace.code_form.remember_model();
        workspace.code_form.take_agent(SessionAgent::Claude);
        workspace.code_form.model = Some("sonnet".into());
        workspace.code_form.effort = Some(Effort::High);
        workspace.code_form.remember_model();
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        let row = |agent, model: &str| LaunchRow {
            agent,
            model: Some(model.into()),
        };
        assert_eq!(
            workspace.launch_row_effort(&row(SessionAgent::Claude, "sonnet")),
            Some(Effort::High)
        );
        assert_eq!(workspace.launch_row_effort(&row(SessionAgent::Claude, "opus")), None);
        assert_eq!(
            workspace.launch_row_effort(&row(SessionAgent::Codex, "narrow")),
            Some(Effort::Low)
        );
        assert_eq!(workspace.launch_row_effort(&row(SessionAgent::Codex, "plain")), None);
        assert!(workspace.select_launch_row(row(SessionAgent::Codex, "narrow")));
        assert_eq!(workspace.code_form.effort, Some(Effort::Low));
        assert!(workspace.select_launch_row(row(SessionAgent::Codex, "plain")));
        assert_eq!(workspace.code_form.effort, None);
        assert_eq!(
            workspace.code_form.saved_pair(SessionAgent::Codex),
            (Some("plain".into()), None)
        );
    });
}

/// An organization switch reads who pays again: the old organization's payer and pay notice never show in the new one.
/// `Event::Account` for another organization calls `org_pays_changed`; the test calls it alone, because the
/// whole account path starts presence and cloud reads on other threads, which the test scheduler refuses.
#[gpui_kit::test]
fn an_organization_switch_forgets_the_old_organizations_payer_and_spend(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.code_form.access = Some(crate::code_run::AgentAccess {
            subscriptions: true,
            answer: Some(serde_json::json!({ "org": "org-a" })),
        });
        workspace
            .org_scope
            .put_spend(Some(serde_json::json!({ "org": "org-a" })), cx);
        workspace.org_pays_changed(cx);
        // Organization B's spend read fails: nothing of A's comes back.
        workspace.handle(crate::gateway::Event::Spend(None), window, cx);
        assert!(
            workspace.code_form.access.is_none(),
            "A's payer access must not survive the switch"
        );
        assert!(
            workspace.org_scope.entity.read(cx).spend().is_none(),
            "A's spend must not survive the switch"
        );
    });
}

/// The organization menu's switch forgets who pays before it clears the account, so B never shows A's payer or spend,
/// even when B's spend read fails.
#[gpui_kit::test]
fn the_org_menu_switch_forgets_the_old_organizations_payer_and_spend(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.code_form.access = Some(crate::code_run::AgentAccess {
            subscriptions: true,
            answer: Some(serde_json::json!({ "org": "org-a" })),
        });
        workspace
            .org_scope
            .put_spend(Some(serde_json::json!({ "org": "org-a" })), cx);
        let b = crate::workspace::org_menu::Org {
            id: "org-b".into(),
            slug: Some("b".into()),
            name: "B".into(),
            personal: false,
            current: false,
            logo: None,
            role: None,
            provider_org_id: None,
        };
        workspace.switch_org(&b, window, cx);
        workspace.handle(crate::gateway::Event::Spend(None), window, cx);
        assert!(
            workspace.code_form.access.is_none(),
            "A's payer access must not survive the switch"
        );
        assert!(
            workspace.org_scope.entity.read(cx).spend().is_none(),
            "A's spend must not survive the switch"
        );
    });
}

/// A sign-out forgets who pays and what was spent with the rest of the session.
#[gpui_kit::test]
fn a_sign_out_forgets_the_payer_and_spend(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.code_form.access = Some(crate::code_run::AgentAccess {
            subscriptions: true,
            answer: None,
        });
        workspace
            .org_scope
            .put_spend(Some(serde_json::json!({ "org": "org-a" })), cx);
        workspace.clear_session(cx);
        assert!(workspace.code_form.access.is_none());
        assert!(workspace.org_scope.entity.read(cx).spend().is_none());
    });
}

/// An organization switch while a chat answers stops that answer as Stop does: the chat stays open, so an answer left
/// streaming would show Thinking and animate forever. `Event::Account` for another organization calls
/// `cancel_live_chats`; the test calls it alone, for the same reason as the payer test above.
#[gpui_kit::test]
fn an_organization_switch_stops_the_open_chats_running_answer(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.chat_turns.turn += 1;
        workspace.chat_turns.asking = Some(workspace.chat_turns.turn);
        let entries = vec![
            crate::workspace::Entry::user(1, "question".into()),
            crate::workspace::Entry::answer(2, "half an", true, cx),
        ];
        workspace.open_chat.set_entries(entries, cx);
        workspace.cancel_live_chats(cx);
        let answer = workspace
            .open_chat
            .entries(cx)
            .last()
            .expect("the answer stays on screen");
        assert!(workspace.chat_turns.asking.is_none());
        assert!(!answer.streaming, "the answer must not keep showing Thinking");
        assert!(answer.stopped, "the answer shows as stopped, as after Stop");
        assert_eq!(answer.streamed, "half an", "what streamed stays");
    });
}

/// The composer's "+" opens its menu, and a second press on it closes the menu. The menu's backdrop takes that press,
/// so the button cannot reopen the menu on the same press.
// GPUI only records selector bounds when its dependency has debug assertions.
#[cfg(debug_assertions)]
#[gpui_kit::test]
fn a_second_click_on_attach_closes_its_menu(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let click_attach = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let attach = cx
            .debug_bounds("composer-attach")
            .expect("the attach button is visible");
        cx.simulate_click(attach.center(), gpui_kit::Modifiers::none());
    };
    click_attach(cx);
    workspace.update_in(cx, |workspace, _, _| {
        assert!(workspace.overlay.attach_menu(), "the first click opens")
    });
    click_attach(cx);
    workspace.update_in(cx, |workspace, _, _| {
        assert!(!workspace.overlay.attach_menu(), "the second click closes")
    });
}

#[cfg(debug_assertions)]
#[gpui_kit::test]
fn cross_agent_confirmation_cancel_and_confirm_use_the_same_session_and_original_source(cx: &mut TestAppContext) {
    use std::sync::Mutex;
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    cx.run_until_parked();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let replies = Arc::new(Mutex::new(Vec::new()));
    let transport = {
        let calls = calls.clone();
        let replies = replies.clone();
        crate::workspace::runs::Runs::deferred_source(
            crate::workspace::runs::Source::Local {
                data: "fixture-store".into(),
                scope: "fixture-org".into(),
            },
            Arc::new(move |name, args| {
                let (send, receive) = futures::channel::oneshot::channel();
                if name == "wb_thread_switch_agent" {
                    calls.lock().expect("fixture lock").push((name, args));
                    replies.lock().expect("fixture lock").push(send);
                } else {
                    let _ = send.send(Err("No transcript in this fixture".into()));
                }
                receive
            }),
        )
    };
    let prepare = |workspace: &mut Workspace, window: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Workspace>| {
        workspace.pick_model_row(
            LaunchRow {
                agent: SessionAgent::Codex,
                model: Some("gpt-5".into()),
            },
            window,
            cx,
        );
        assert!(matches!(&workspace.view, View::Code(view) if view.agent_switch.is_some()));
    };
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .code_state
            .run_fixtures
            .insert("switch-ui-session".into(), transport.clone());
        workspace.code_list.error = None;
        workspace.code_list.loaded = true;
        workspace.code_agents = vec![
            agent(SessionAgent::Claude, &["sonnet"]),
            agent(SessionAgent::Codex, &["gpt-5"]),
        ];
        let summary = serde_json::from_value(serde_json::json!({
            "id":"switch-ui-session", "projectId":"local-project", "title":"Keep this thread", "agent":"claude",
            "model":"sonnet", "permissionMode":"default", "effort":"high", "via":"nexus",
            "status":"idle", "costUsd":1.0, "nexusSessions":[], "contextTokens":12000,
            "contextWindow":200000, "createdAt":0, "updatedAt":1, "archived":false
        }))
        .expect("summary");
        workspace.code_list.archived = vec![crate::code::CodeSession::of(summary)];
        let mut view = crate::workspace::code_view::new_code_view("switch-ui-session".into(), window, cx);
        view.dock.menu = Some(crate::workspace::code_dock::Menu::Model);
        workspace.view = View::Code(view);
        prepare(workspace, window, cx);
        assert_eq!(
            workspace.code_session().expect("current session").agent,
            SessionAgent::Claude
        );
        assert!(
            calls.lock().expect("fixture lock").is_empty(),
            "choosing a row must not switch before confirmation"
        );
    });
    let click = |cx: &mut VisualTestContext, id: &'static str| {
        cx.run_until_parked();
        workspace.update_in(cx, |workspace, _, _| {
            assert!(
                matches!(&workspace.view, View::Code(view) if view.agent_switch.is_some()),
                "confirmation must stay open"
            );
            assert!(
                workspace.code_list.error.is_none(),
                "unexpected store error: {:?}",
                workspace.code_list.error
            );
            assert!(workspace.code_session().is_some(), "session must remain visible");
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = cx.debug_bounds(id).unwrap_or_else(|| panic!("missing {id}"));
        cx.simulate_click(bounds.center(), gpui_kit::Modifiers::none());
    };
    click(cx, "agent-switch-cancel");
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(matches!(&workspace.view, View::Code(view) if view.agent_switch.is_none()));
        assert!(calls.lock().expect("fixture lock").is_empty());
        let View::Code(view) = &mut workspace.view else {
            panic!("session")
        };
        view.dock.menu = Some(crate::workspace::code_dock::Menu::Model);
        // The catalog refresh is isolated from the user's installed agents.
        workspace.code_agents = vec![
            agent(SessionAgent::Claude, &["sonnet"]),
            agent(SessionAgent::Codex, &["gpt-5"]),
        ];
        prepare(workspace, window, cx);
    });
    click(cx, "agent-switch-confirm");
    workspace.update_in(cx, |workspace, _, cx| {
        let recorded = calls.lock().expect("fixture lock");
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].0, "wb_thread_switch_agent");
        assert_eq!(recorded[0].1["threadId"], "switch-ui-session");
        assert_eq!(recorded[0].1["expectedAgent"], "claude");
        assert_eq!(recorded[0].1["agent"], "codex");
        assert_eq!(recorded[0].1["model"], "gpt-5");
        drop(recorded);
        workspace.confirm_agent_switch(cx);
        assert_eq!(
            calls.lock().expect("fixture lock").len(),
            1,
            "a second press cannot launch another switch"
        );
    });
    replies
        .lock()
        .expect("fixture lock")
        .pop()
        .expect("switch reply")
        .send(Err("Destination unavailable".into()))
        .expect("reply delivered");
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, _| {
        assert!(matches!(&workspace.view, View::Code(view) if view.agent_switch.as_ref().is_some_and(|s| !s.busy)));
        assert_eq!(
            workspace.code_session().expect("current session").agent,
            SessionAgent::Claude
        );
    });
}

#[gpui_kit::test]
fn local_code_keeps_subscription_routing_and_only_offers_code_projects(cx: &mut TestAppContext) {
    use nexus_workbench::event::Via;

    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.local_mode.opt_in = crate::local_providers_opt_in::enabled_for_test();
        workspace.auth = Auth::Local;
        workspace.view = View::NewCode;
        workspace.code_form.local_subscription = true;

        assert!(workspace.project_picks(cx).is_empty());
        assert_eq!(workspace.code_form.effective_via(), Via::Subscription);
        workspace.open_settings(crate::workspace::settings_view::SettingsSection::Appearance, window, cx);
        assert!(matches!(workspace.view, View::Settings(_)));
        workspace.start_new_session(window, cx);
        assert!(matches!(workspace.view, View::NewCode));
    });
}

#[gpui_kit::test]
fn a_session_with_no_project_lists_the_same_models_as_one_in_a_project(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        let with_project = workspace.launch_rows(cx);
        workspace.code_form.plain = true;
        workspace.prepare_model_search(window, cx);
        // Who pays and which agent runs come from the pick alone: No project hides no plan's models.
        assert_eq!(workspace.launch_rows(cx), with_project);
        assert!(
            workspace
                .launch_rows(cx)
                .iter()
                .any(|row| row.agent == SessionAgent::Claude)
        );
        let plan = LaunchRow {
            agent: SessionAgent::Codex,
            model: Some("gpt-5".into()),
        };
        workspace.pick_launch_row(plan, window, cx);
        assert_eq!(workspace.code_form.agent, SessionAgent::Codex);
        assert!(workspace.code_form.plain, "a model pick leaves the context row alone");
    });
}

#[gpui_kit::test]
fn an_open_gateway_chat_lists_gateway_models_under_the_nexus_agent(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        let rows = workspace.launch_rows(cx);
        assert!(rows.iter().all(|row| row.agent == SessionAgent::Nexus));
        // Auto, then the usable models: off and unusable ones are not listed.
        let ids: Vec<Option<&str>> = rows.iter().map(|row| row.model.as_deref()).collect();
        assert_eq!(ids, [None, Some("openai/gpt-5"), Some("anthropic/claude-5")]);
        workspace.pick_model_row(rows[2].clone(), window, cx);
        assert_eq!(
            workspace.model.as_ref().map(|model| model.id.as_str()),
            Some("anthropic/claude-5")
        );
        assert_eq!(workspace.overlay.launch_menu(), None);
    });
}

/// A new session with OpenCode on Gateway's catalog browsed: more rows than the panel can show at once.
fn big_panel(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    // An in-process fake, not `Gateway::for_view_test`: that one sends real requests from the Code runtime's
    // thread, and their answers wake GPUI from that thread, which fails the test at random.
    let gateway = crate::workspace::navigation::test_backend::BackendProbe::new();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.code_form = CodeForm::default();
        workspace.code_form.org = None;
        workspace.auth = Auth::SignedIn;
        workspace.view = View::NewCode;
        workspace.models = (0..300)
            .map(|ix| chat_model(&format!("maker{}/model-{ix}", ix % 12), "openai", true, false))
            .collect();
        // Codex runs on every system, so its long catalog keeps the list long where OpenCode's rows are hidden (Windows).
        let codex_models: Vec<String> = (0..300).map(|ix| format!("gpt-{ix}")).collect();
        let codex_models: Vec<&str> = codex_models.iter().map(String::as_str).collect();
        workspace.code_agents = vec![
            agent(SessionAgent::Claude, &["sonnet", "opus"]),
            agent(SessionAgent::Codex, &codex_models),
            agent(SessionAgent::Opencode, &["own-1", "own-2"]),
        ];
        workspace.code_form.access = Some(crate::code_run::AgentAccess {
            subscriptions: true,
            answer: Some(serde_json::json!({ "agents": [] })),
        });
        workspace.code_form.agent = SessionAgent::Opencode;
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        workspace.browse_all_models(cx);
        cx.notify();
    });
    cx.run_until_parked();
    (workspace, cx)
}

#[gpui_kit::test]
fn a_long_model_list_builds_only_the_rows_on_screen_and_the_cursor_reveals_the_last(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = big_panel(cx);
    let rows = workspace.update(cx, |workspace, cx| workspace.launch_rows(cx).len());
    assert!(rows > 300, "the fixture lists more rows than the panel shows: {rows}");
    let last = rows - 1;
    // The row ids a person can see, as the frame lays them out.
    let last_id: &'static str = Box::leak(format!("launch-row-{last}").into_boxed_str());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("launch-row-0").is_some(), "the first row is on screen");
    assert!(
        cx.debug_bounds(last_id).is_none(),
        "the last row is not built before the list scrolls"
    );

    // ↑ from the first row wraps to the last, and the list brings it into view.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.composer.edit(cx, |composer, _| composer.picker.cursor = 0);
        workspace.on_keystroke(&Keystroke::parse("up").unwrap(), window, cx);
        assert_eq!(workspace.composer.state(cx).picker.cursor, last);
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let list = cx.debug_bounds("launch-model-list").expect("the panel's list draws");
    let row = cx
        .debug_bounds(last_id)
        .expect("the last row is built once the cursor reaches it");
    assert!(
        row.top() >= list.top() && row.bottom() <= list.bottom(),
        "the cursor's row is inside the list: {row:?} in {list:?}"
    );
}

const MACHINE: &str = "builder-machine";

#[derive(Clone, Default)]
struct MachineCalls {
    calls: Arc<Mutex<Vec<(&'static str, Value)>>>,
}

impl MachineCalls {
    fn runs(&self, source: Source) -> Runs {
        let calls = self.calls.clone();
        Runs::deferred_source(
            source,
            Arc::new(move |name, args| {
                calls.lock().unwrap().push((name, args));
                let (send, receive) = oneshot::channel();
                let _ = send.send(if name == "wb_thread_update" || name == "wb_thread_switch_agent" {
                    Ok(Value::Null)
                } else {
                    Err("No transcript in this fixture".into())
                });
                receive
            }),
        )
    }

    fn sent(&self, name: &str) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(called, _)| *called == name)
            .map(|(_, args)| args.clone())
            .collect()
    }
}

fn gateway_model(id: &str, name: &str, status: &str, allowed: bool) -> ModelChoice {
    let maker = id.split('/').next().unwrap_or("nexus");
    ModelChoice::from_json(&json!({
        "id": id,
        "name": name,
        "owned_by": maker,
        "status": status,
        "allowed": allowed,
        "surfaces": ["chat"],
        "pricing": { "output": 10.0 },
    }))
    .unwrap_or_else(|| panic!("gateway model {id}"))
}

fn deferred_fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let gateway = crate::workspace::navigation::test_backend::BackendProbe::new();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace
    });
    (workspace, cx)
}

fn existing_nexus_picker(cx: &mut TestAppContext, source: Source, machine: Option<&str>) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let nexus = agent(SessionAgent::Nexus, &[]);
    let _agents = crate::code_run::fixture_agents(vec![nexus.clone()]);
    let (workspace, cx) = deferred_fixture(cx);
    let calls = MachineCalls::default();
    let id = "nexus-gateway-picker";
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.code_form = CodeForm::default();
        workspace.code_form.org = None;
        workspace.auth = Auth::SignedIn;
        // Actual Gateway catalog rows: provider-qualified ids, denied rows and coming-soon rows.
        workspace.models = vec![
            gateway_model("nexus/auto", "Auto", "supported", true),
            gateway_model("anthropic/claude-opus-5.5", "Opus 5.5", "supported", true),
            gateway_model("openai/gpt-5.2", "GPT-5.2", "supported", true),
            gateway_model("anthropic/claude-denied", "Denied model", "supported", false),
            gateway_model("openai/gpt-soon", "Coming soon", "coming_soon", true),
        ];
        workspace.code_agents = vec![nexus];
        workspace.code_state.run_fixtures.insert(id.into(), calls.runs(source));
        let thread = serde_json::from_value(json!({
            "id": id, "projectId": "picker-project", "title": "Fixture", "agent": "nexus",
            "model": "anthropic/claude-opus-5.5", "permissionMode": "default", "effort": null,
            "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
            "contextTokens": null, "contextWindow": null, "createdAt": 0, "updatedAt": 1,
            "archived": false,
        }))
        .expect("fixture thread");
        let mut session = crate::code::CodeSession::of(thread);
        session.machine = machine.map(str::to_owned);
        workspace.projects = vec![crate::code::CodeProject {
            id: "picker-project".into(),
            name: "Fixture".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![session],
            machine: machine.map(str::to_owned),
            added_at: 0,
            empty_workspace: false,
        }];
        if let Some(machine) = machine {
            workspace.code_form.harness = Some(RemoteHarness {
                machine: machine.into(),
                agents: vec![agent(SessionAgent::Nexus, &[])],
                error: None,
                checking: true,
                check_started: Some(std::time::Instant::now()),
            });
        }
        let mut view = crate::workspace::code_view::new_code_view(id.into(), window, cx);
        view.dock.menu = Some(Menu::Model);
        workspace.view = View::Code(view);
        workspace.prepare_model_search(window, cx);

        if machine.is_some() {
            workspace.code_form.harness.as_mut().unwrap().agents.clear();
            assert!(workspace.launch_rows(cx).is_empty(), "waiting runtime hides rows");
            workspace.pick_model_row(
                LaunchRow {
                    agent: SessionAgent::Nexus,
                    model: Some("openai/gpt-5.2".into()),
                },
                window,
                cx,
            );
            assert!(calls.sent("wb_thread_update").is_empty());
            workspace.code_form.harness.as_mut().unwrap().agents = vec![agent(SessionAgent::Nexus, &[])];
            workspace.code_form.harness.as_mut().unwrap().error = Some("offline".into());
            assert!(workspace.launch_rows(cx).is_empty(), "runtime error hides rows");
            workspace.code_form.harness.as_mut().unwrap().error = None;
        }

        let rows = workspace.launch_rows(cx);
        let ids: Vec<Option<&str>> = rows.iter().map(|row| row.model.as_deref()).collect();
        assert!(
            ids.contains(&Some("anthropic/claude-opus-5.5")),
            "the Gateway Opus row is listed: {ids:?}"
        );
        assert!(
            ids.contains(&Some("openai/gpt-5.2")),
            "the Gateway GPT row is listed: {ids:?}"
        );
        assert!(!ids.contains(&Some("anthropic/claude-denied")), "{ids:?}");
        assert!(!ids.contains(&Some("openai/gpt-soon")), "{ids:?}");
        assert!(!ids.contains(&Some("nexus/auto")), "{ids:?}");

        for denied in ["anthropic/claude-denied", "openai/gpt-soon"] {
            workspace.pick_model_row(
                LaunchRow {
                    agent: SessionAgent::Nexus,
                    model: Some(denied.into()),
                },
                window,
                cx,
            );
        }
        assert!(calls.sent("wb_thread_update").is_empty(), "denied rows cannot update");

        let gpt = LaunchRow {
            agent: SessionAgent::Nexus,
            model: Some("openai/gpt-5.2".into()),
        };
        workspace.pick_model_row(gpt.clone(), window, cx);
        assert_eq!(calls.sent("wb_thread_update").len(), 1);
        // A closed session menu ignores a stale click.
        workspace.pick_model_row(gpt, window, cx);
        assert_eq!(calls.sent("wb_thread_update").len(), 1);
        if let View::Code(view) = &mut workspace.view {
            view.dock.menu = Some(Menu::Model);
        }
        workspace.pick_model_row(
            LaunchRow {
                agent: SessionAgent::Nexus,
                model: Some("anthropic/claude-opus-5.5".into()),
            },
            window,
            cx,
        );
        let updates = calls.sent("wb_thread_update");
        assert_eq!(updates.len(), 2, "one thread update per pick");
        assert_eq!(updates[0]["threadId"], id);
        assert_eq!(updates[0]["model"], "openai/gpt-5.2");
        assert_eq!(updates[1]["threadId"], id);
        assert_eq!(updates[1]["model"], "anthropic/claude-opus-5.5");
        assert_eq!(workspace.code_session().expect("session").agent, SessionAgent::Nexus);
        assert!(calls.sent("wb_thread_switch_agent").is_empty(), "no agent handoff");
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn existing_nexus_session_picker_switches_gateway_models_on_local_runner(cx: &mut TestAppContext) {
    existing_nexus_picker(
        cx,
        Source::Local {
            data: "nexus-picker-store".into(),
            scope: "fixture-org".into(),
        },
        None,
    );
}

#[gpui_kit::test]
fn existing_nexus_session_picker_switches_gateway_models_on_machine_runner(cx: &mut TestAppContext) {
    existing_nexus_picker(cx, Source::Machine(MACHINE.into()), Some(MACHINE));
}

#[cfg(debug_assertions)]
#[gpui_kit::test]
fn cloud_opencode_refused_plan_keeps_confirmation_even_with_skip_notice(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = deferred_fixture(cx);
    let calls = MachineCalls::default();
    let id = "cloud-opencode-switch";
    // OpenCode is absent from the handoff picker. Set up the confirmation directly to test its payer rules.
    let seed_switch = |workspace: &mut Workspace| {
        let runs = workspace.runs(id).expect("fixture runs");
        let skip_notice = workspace.code_form.skip_agent_switch_notice();
        let View::Code(view) = &mut workspace.view else {
            panic!("code view");
        };
        view.agent_switch = Some(crate::workspace::agent_switch::PendingSwitch {
            target: nexus_workbench::agent_switch::AgentSwitch {
                expected_agent: SessionAgent::Claude,
                agent: SessionAgent::Opencode,
                model: Some("anthropic/opus".into()),
                effort: None,
                via: Via::Subscription,
                account: None,
                fast: false,
            },
            source: runs.source(),
            runs,
            busy: false,
            skip_notice,
            error: None,
            context_tokens: None,
        });
    };
    let click = |cx: &mut VisualTestContext, selector: &'static str| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        cx.simulate_click(bounds.center(), gpui_kit::Modifiers::none());
    };
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.code_form = CodeForm::default();
        workspace.code_form.org = None;
        workspace.code_form.remembered = json!({ "skipAgentSwitchNotice": true });
        workspace.auth = Auth::SignedIn;
        workspace.code_list.error = None;
        workspace.code_list.loaded = true;
        workspace.set_cloud_machines(vec![crate::code::cloud_children::tests::machine(
            MACHINE,
            "cs_chat",
            crate::cloud::CloudState::Ready,
        )]);
        workspace.code_form.harness = Some(RemoteHarness {
            machine: MACHINE.into(),
            agents: vec![
                agent(SessionAgent::Claude, &["opus"]),
                agent(SessionAgent::Opencode, &["anthropic/opus"]),
            ],
            error: None,
            checking: true,
            check_started: Some(std::time::Instant::now()),
        });
        workspace
            .code_state
            .run_fixtures
            .insert(id.into(), calls.runs(Source::Machine(MACHINE.into())));
        let thread = serde_json::from_value(json!({
            "id": id, "projectId": "cloud-project", "title": "Cloud fixture", "agent": "claude",
            "model": "opus", "permissionMode": "default", "effort": null, "via": "subscription",
            "status": "idle", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
            "contextWindow": null, "createdAt": 0, "updatedAt": 1, "archived": false,
        }))
        .expect("fixture thread");
        let mut session = crate::code::CodeSession::of(thread);
        session.machine = Some(MACHINE.into());
        workspace.projects = vec![crate::code::CodeProject {
            id: "cloud-project".into(),
            name: "Cloud fixture".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![session],
            machine: Some(MACHINE.into()),
            added_at: 0,
            empty_workspace: false,
        }];
        workspace.view = View::Code(crate::workspace::code_view::new_code_view(id.into(), window, cx));

        seed_switch(workspace);
        // The skip notice path calls the same confirmation action as the Switch button.
        workspace.confirm_agent_switch(cx);
        let switch = match &workspace.view {
            View::Code(view) => view.agent_switch.as_ref().expect("confirmation stays open"),
            _ => panic!("code view"),
        };
        assert!(!switch.busy, "skip notice cannot auto-confirm a refused cloud plan");
        assert_eq!(switch.target.via, Via::Subscription, "payer is not silently changed");
        assert!(
            calls.sent("wb_thread_switch_agent").is_empty(),
            "no refused plan switch is sent"
        );
    });
    click(cx, "agent-switch-cancel");
    workspace.update_in(cx, |workspace, _, cx| {
        assert!(matches!(&workspace.view, View::Code(view) if view.agent_switch.is_none()));
        assert!(calls.sent("wb_thread_switch_agent").is_empty(), "cancel sends nothing");
        seed_switch(workspace);
        assert!(matches!(&workspace.view, View::Code(view) if view.agent_switch.as_ref().is_some_and(|s| !s.busy)));
        workspace.confirm_agent_switch(cx);
        assert!(
            calls.sent("wb_thread_switch_agent").is_empty(),
            "My plan is refused for cloud OpenCode"
        );
        let switch = match &workspace.view {
            View::Code(view) => view.agent_switch.as_ref(),
            _ => None,
        };
        assert!(
            switch.is_some_and(|s| !s.busy && s.target.via == Via::Subscription),
            "the choice stays open with the original payer"
        );
    });
    let refusal_visible = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("agent-switch-plan-refusal").is_some()
    };
    assert!(refusal_visible(cx));
    click(cx, "agent-switch-payer-subscription");
    assert!(refusal_visible(cx), "the same payer must keep the refusal visible");
    click(cx, "agent-switch-payer-nexus");
    assert!(!refusal_visible(cx));
    let warning = "The switch's answer was lost. Refresh this session before retrying.";
    workspace.update_in(cx, |workspace, _, _| {
        let View::Code(view) = &mut workspace.view else {
            panic!("code view")
        };
        view.agent_switch.as_mut().expect("confirmation").error = Some(warning.into());
    });
    click(cx, "agent-switch-payer-subscription");
    assert!(refusal_visible(cx), "the refusal must return with My plan");
    workspace.update_in(cx, |workspace, _, _| {
        let View::Code(view) = &workspace.view else {
            panic!("code view")
        };
        assert_eq!(
            view.agent_switch.as_ref().expect("confirmation").error.as_deref(),
            Some(warning)
        );
    });
    click(cx, "agent-switch-payer-nexus");
    click(cx, "agent-switch-confirm");
    workspace.update_in(cx, |_, _, _| {
        let sent = calls.sent("wb_thread_switch_agent");
        assert_eq!(sent.len(), 1, "one switch after the Organization choice");
        assert_eq!(sent[0]["threadId"], id);
        assert_eq!(sent[0]["expectedAgent"], "claude");
        assert_eq!(sent[0]["agent"], "opencode");
        assert_eq!(sent[0]["model"], "anthropic/opus");
        assert_eq!(sent[0]["via"], "nexus");
    });
    cx.run_until_parked();
}
