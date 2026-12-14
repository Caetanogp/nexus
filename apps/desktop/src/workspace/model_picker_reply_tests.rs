use super::{ID, ORG, Updates, fixture, open, row};
use crate::workspace::{View, Workspace};
use gpui_kit::TestAppContext;
use nexus_workbench::event::{Effort, PermissionMode, SessionAgent};
use serde_json::{Value, json};

fn set_org(workspace: &mut Workspace, cx: &mut gpui_kit::App) {
    workspace.org_scope.put_account(
        crate::gateway::Account::from_json(&json!({"tenant":{"id":ORG},"role":"admin"})),
        cx,
    );
}

fn new_form(workspace: &mut Workspace) {
    workspace.view = View::NewCode;
    workspace.code_form.restore(ORG);
}

fn defaults() -> Value {
    crate::paths::new_session_defaults(ORG)
}

#[gpui_kit::test]
fn an_older_reply_cannot_replace_a_newer_accepted_pick(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("high"), None);
        set_org(workspace, cx);
        workspace.update_session(Some(Some("plain".into())), None, None, cx);
        workspace.update_session(Some(Some("narrow".into())), None, None, cx);
    });
    let (older, old_answer) = updates.take();
    let (newer, new_answer) = updates.take();
    assert_eq!(older.model.as_deref(), Some("plain"));
    assert_eq!(newer.model.as_deref(), Some("narrow"));
    new_answer.send(Ok(Value::Null)).unwrap();
    cx.run_until_parked();
    assert_eq!(defaults()["models"]["codex"], json!({"model":"narrow","effort":"high"}));
    old_answer.send(Ok(Value::Null)).unwrap();
    cx.run_until_parked();
    assert_eq!(defaults()["models"]["codex"], json!({"model":"narrow","effort":"high"}));
}

#[gpui_kit::test]
fn a_new_session_pick_supersedes_an_open_sessions_waiting_reply(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("high"), None);
        set_org(workspace, cx);
        workspace.update_session(Some(Some("plain".into())), None, None, cx);
        new_form(workspace);
        assert!(workspace.select_launch_row(row("narrow")));
    });
    let saved = defaults();
    assert_eq!(saved["models"]["codex"]["model"], "narrow");
    updates.take().1.send(Ok(Value::Null)).unwrap();
    cx.run_until_parked();
    assert_eq!(defaults(), saved);
}

#[gpui_kit::test]
fn a_panel_mode_pick_does_not_supersede_a_model_and_effort_pick(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("high"), None);
        set_org(workspace, cx);
        let row = row("narrow");
        let (model, effort, mode) =
            workspace.panel_session_update(&row, super::super::super::PanelPick::Effort(Some(Effort::Low)));
        workspace.update_session_from_panel(model, effort, mode, cx);
        workspace.pick_panel_mode(row, PermissionMode::Plan, cx);
    });
    let (model, model_reply) = updates.take();
    let (mode, mode_reply) = updates.take();
    assert_eq!(model.model.as_deref(), Some("narrow"));
    assert_eq!(model.effort.as_deref(), Some("low"));
    assert_eq!(mode.permission_mode.as_deref(), Some("plan"));
    model_reply.send(Ok(Value::Null)).unwrap();
    cx.run_until_parked();
    mode_reply.send(Ok(Value::Null)).unwrap();
    cx.run_until_parked();
    let saved = defaults();
    assert_eq!(saved["models"]["codex"], json!({"model":"narrow","effort":"low"}));
    // The session took the mode; New session's default did not.
    assert!(saved["mode"].is_null());
}

#[gpui_kit::test]
fn a_linked_model_refusal_is_shown_after_a_permission_cycle(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("high"), Some("parent"));
        set_org(workspace, cx);
        workspace.update_session(Some(Some("plain".into())), None, None, cx);
        workspace.cycle_open_session_mode(
            SessionAgent::Codex,
            PermissionMode::Auto,
            Some(PermissionMode::Auto),
            cx,
        );
    });
    let (model, model_reply) = updates.take();
    let (mode, _mode_reply) = updates.take();
    assert_eq!(model.effort.as_deref(), Some(""));
    assert_eq!(
        mode.permission_mode.as_deref(),
        Some(PermissionMode::AcceptEdits.as_str())
    );
    model_reply
        .send(Err("This session can't use the model's default level.".into()))
        .unwrap();
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.composer.state(cx).note.as_deref(),
            Some("This session can't use the model's default level.")
        );
    });
}

#[gpui_kit::test]
fn opening_a_project_draft_does_not_supersede_a_waiting_model_pick(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    crate::paths::save_new_session_defaults(
        ORG,
        json!({"agent": "codex", "models": {"codex": {"model": "wide", "effort": "high"}}}),
    );
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("high"), None);
        set_org(workspace, cx);
        workspace.update_session(Some(Some("narrow".into())), None, None, cx);
        workspace.open_new_code_in("local-project".into(), window, cx);
    });
    assert_eq!(defaults()["project"], "local-project");
    assert_eq!(defaults()["models"]["codex"]["model"], "wide");
    updates.take().1.send(Ok(Value::Null)).unwrap();
    cx.run_until_parked();
    assert_eq!(defaults()["models"]["codex"], json!({"model":"narrow","effort":"high"}));
}

#[gpui_kit::test]
fn an_open_sessions_mode_change_stays_with_that_session(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    crate::paths::save_new_session_defaults(ORG, json!({"agent":"claude","mode":"default"}));
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("high"), None);
        set_org(workspace, cx);
        workspace.update_session(None, None, Some(PermissionMode::Plan), cx);
        new_form(workspace);
    });
    updates.take().1.send(Ok(Value::Null)).unwrap();
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, _| {
        let form = &mut workspace.code_form;
        assert_eq!(form.agent, SessionAgent::Claude);
        assert_eq!(form.mode, PermissionMode::Default);
        form.take_agent(SessionAgent::Codex);
        form.toggle_favorite(&row("plain"));
    });
    // New sessions keep the person's own default.
    assert_eq!(defaults()["mode"], "default");
}

#[gpui_kit::test]
fn an_accepted_pick_merges_into_live_defaults_without_rewriting_the_draft(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    crate::paths::save_new_session_defaults(
        ORG,
        json!({
            "agent":"codex","models":{"codex":{"model":"wide","effort":"xhigh"}},
            "mode":PermissionMode::Default.as_str()
        }),
    );
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("xhigh"), None);
        set_org(workspace, cx);
        workspace.update_session(Some(Some("narrow".into())), None, Some(PermissionMode::Plan), cx);
        new_form(workspace);
    });
    updates.take().1.send(Ok(Value::Null)).unwrap();
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, _| {
        let form = &mut workspace.code_form;
        assert_eq!(form.model.as_deref(), Some("wide"));
        assert_eq!(form.effort, Some(Effort::Xhigh));
        assert_eq!(form.mode, PermissionMode::Default);
        form.toggle_favorite(&row("plain"));
        assert_eq!(form.model.as_deref(), Some("wide"));
    });
    let saved = defaults();
    assert_eq!(saved["models"]["codex"], json!({"model":"narrow","effort":null}));
    assert_eq!(saved["mode"], "default");
    assert_eq!(saved["favorites"], json!(["codex/plain"]));
}

#[gpui_kit::test]
fn a_refusal_is_shown_only_on_its_session_and_clears_on_success(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    let session = workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("high"), None);
        set_org(workspace, cx);
        workspace.update_session(Some(Some("plain".into())), None, None, cx);
        workspace.code_list.archived[0].clone()
    });
    updates.take().1.send(Err("Model refused.".into())).unwrap();
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(workspace.composer.state(cx).note.as_deref(), Some("Model refused."));
        workspace.code_list.archived = vec![session.clone()];
        assert!(matches!(&workspace.view, View::Code(view) if view.id == ID));
        workspace.update_session(Some(Some("narrow".into())), None, None, cx);
    });
    updates.take().1.send(Ok(Value::Null)).unwrap();
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert!(workspace.composer.state(cx).note.is_none());
        workspace.code_list.archived = vec![session];
        workspace.update_session(Some(Some("plain".into())), None, None, cx);
        workspace.view = View::NewCode;
    });
    updates
        .take()
        .1
        .send(Err("Model refused after navigation.".into()))
        .unwrap();
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| assert!(workspace.composer.state(cx).note.is_none()));
}
