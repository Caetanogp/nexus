use super::{LaunchRow, codex_effort_catalog, fixture};
use crate::workspace::{View, Workspace, code_dock::Menu, runs::Runs};
use futures::channel::oneshot;
use gpui_kit::{Context, TestAppContext, Window};
use nexus_workbench::{
    api::UpdateArgs,
    event::{Effort, Pending, SessionAgent},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[path = "model_picker_reply_tests.rs"]
mod replies;

const ID: &str = "effort-dock-thread";
const ORG: &str = "effort-dock-org";
type Reply = oneshot::Sender<Result<Value, String>>;

#[derive(Default, Clone)]
struct Updates(Arc<Mutex<Vec<(UpdateArgs, Reply)>>>);

impl Updates {
    fn runs(&self) -> Runs {
        let updates = self.clone();
        Runs::deferred(
            "effort-dock-fixture",
            Arc::new(move |name, args| {
                let (send, receive) = oneshot::channel();
                if name == "wb_thread_update" {
                    updates
                        .0
                        .lock()
                        .unwrap()
                        .push((serde_json::from_value(args).unwrap(), send));
                } else {
                    drop(send.send(Err("Unused fixture command".into())));
                }
                receive
            }),
        )
    }

    #[track_caller]
    fn take(&self) -> (UpdateArgs, Reply) {
        let mut updates = self.0.lock().unwrap();
        assert!(!updates.is_empty(), "the picker must send an update");
        updates.remove(0)
    }
}

fn open(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
    updates: &Updates,
    level: Option<&str>,
    parent: Option<&str>,
) {
    workspace.code_state.run_fixtures.insert(ID.into(), updates.runs());
    workspace.code_agents = vec![codex_effort_catalog()];
    workspace.code = None;
    workspace.runner = None;
    let thread = serde_json::from_value(json!({
        "id": ID, "projectId": "local-project", "title": "Fixture", "agent": "codex",
        "model": "wide", "permissionMode": "default", "effort": level, "via": "subscription",
        "status": "running", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
        "contextWindow": null, "createdAt": 0, "updatedAt": 1, "archived": false, "parentThreadId": parent,
    }))
    .unwrap();
    workspace.code_list.archived = vec![crate::code::CodeSession::of(thread)];
    let mut view = crate::workspace::code_view::new_code_view(ID.into(), window, cx);
    view.dock.menu = Some(Menu::Model);
    workspace.view = View::Code(view);
}

fn row(model: &str) -> LaunchRow {
    LaunchRow {
        agent: SessionAgent::Codex,
        model: Some(model.into()),
    }
}

#[gpui_kit::test]
fn model_row_saves_a_reset_only_after_workbench_accepts_the_update(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("xhigh"), None);
        workspace.org_scope.put_account(
            crate::gateway::Account::from_json(&json!({"tenant":{"id":ORG},"role":"admin"})),
            cx,
        );
        workspace.composer.edit(cx, |composer, _| composer.picker.browse = true);
        workspace.pick_model_row(row("narrow"), window, cx);
    });
    let (patch, answer) = updates.take();
    assert_eq!(patch.model.as_deref(), Some("narrow"));
    assert_eq!(patch.effort.as_deref(), Some(""));
    assert!(crate::paths::new_session_defaults(ORG).is_null());
    answer.send(Ok(Value::Null)).unwrap();
    cx.run_until_parked();
    assert_eq!(
        crate::paths::new_session_defaults(ORG)["models"]["codex"],
        json!({"model":"narrow","effort":null})
    );
}

#[gpui_kit::test]
fn shortcut_lowers_linked_effort_and_a_refused_model_pick_does_not_replace_it(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("xhigh"), Some("parent"));
        workspace.org_scope.put_account(
            crate::gateway::Account::from_json(&json!({"tenant":{"id":ORG},"role":"admin"})),
            cx,
        );
        workspace.on_cycle_model(&crate::workspace::session_keys::CycleModel, window, cx);
    });
    let (patch, answer) = updates.take();
    assert_eq!(patch.model.as_deref(), Some("narrow"));
    assert_eq!(patch.effort.as_deref(), Some("high"));
    answer.send(Ok(Value::Null)).unwrap();
    cx.run_until_parked();
    let saved = crate::paths::new_session_defaults(ORG);
    assert_eq!(saved["models"]["codex"], json!({"model":"narrow","effort":"high"}));

    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("high"), Some("parent"));
        workspace.update_session(Some(Some("plain".into())), None, None, cx);
    });
    let (patch, answer) = updates.take();
    assert_eq!(patch.model.as_deref(), Some("plain"));
    assert_eq!(patch.effort.as_deref(), Some(""));
    answer
        .send(Err("This session can't use the model's default level.".into()))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(crate::paths::new_session_defaults(ORG), saved);
}

#[gpui_kit::test]
fn saving_a_model_before_discovery_keeps_the_usual_level(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("xhigh"), None);
        workspace.org_scope.put_account(
            crate::gateway::Account::from_json(&json!({"tenant":{"id":ORG},"role":"admin"})),
            cx,
        );
        workspace.code_agents.clear();
        workspace.update_session(Some(Some("narrow".into())), None, None, cx);
    });
    let (patch, answer) = updates.take();
    assert_eq!(patch.model.as_deref(), Some("narrow"));
    assert_eq!(patch.effort.as_deref(), Some("xhigh"));
    answer.send(Ok(Value::Null)).unwrap();
    cx.run_until_parked();
    assert_eq!(
        crate::paths::new_session_defaults(ORG)["models"]["codex"],
        json!({"model":"narrow","effort":"xhigh"})
    );
}

#[gpui_kit::test]
fn the_model_switch_repeats_pending_and_explicit_levels(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("xhigh"), None);
        workspace.code_list.archived[0].pending = Some(Pending {
            effort: Some(Some(Effort::High)),
            ..Pending::default()
        });
        workspace.update_session(Some(Some("narrow".into())), None, None, cx);
        assert_eq!(updates.take().0.effort.as_deref(), Some("high"));

        workspace.code_list.archived[0].pending = Some(Pending {
            effort: Some(None),
            ..Pending::default()
        });
        workspace.update_session(Some(Some("narrow".into())), None, None, cx);
        assert_eq!(updates.take().0.effort.as_deref(), Some(""));

        workspace.code_list.archived[0].effort = None;
        workspace.code_list.archived[0].pending = None;
        workspace.update_session(Some(Some("narrow".into())), Some(None), None, cx);
        assert_eq!(updates.take().0.effort.as_deref(), Some(""));
    });
}

#[gpui_kit::test]
fn the_new_session_shortcut_keeps_a_supported_level_and_drops_it_on_a_plain_model(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        workspace.code_agents = vec![codex_effort_catalog()];
        workspace.code_form.agent = SessionAgent::Codex;
        workspace.code_form.model = Some("wide".into());
        workspace.code_form.effort = Some(Effort::High);
        let cycle = crate::workspace::session_keys::CycleModel;
        workspace.on_cycle_model(&cycle, window, cx);
        assert_eq!(workspace.code_form.model.as_deref(), Some("narrow"));
        assert_eq!(workspace.code_form.effort, Some(Effort::High));

        workspace.on_cycle_model(&cycle, window, cx);
        assert_eq!(workspace.code_form.model.as_deref(), Some("plain"));
        assert_eq!(workspace.code_form.effort, None);
    });
}

#[gpui_kit::test]
fn a_linked_switch_sends_the_lowest_supported_level_when_all_are_higher(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, Some("low"), Some("parent"));
        let narrow = &mut workspace.code_agents[0].models.as_mut().unwrap()[1];
        narrow.efforts = vec![Effort::Medium, Effort::High];
        workspace.update_session(Some(Some("narrow".into())), None, None, cx);
    });
    let (request, _) = updates.take();
    assert_eq!(request.model.as_deref(), Some("narrow"));
    assert_eq!(request.effort.as_deref(), Some("medium"));
}

#[gpui_kit::test]
fn speed_picks_the_other_model_without_resending_default(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, window, cx, &updates, None, Some("parent"));
        workspace.pick_panel_fast(&row("narrow"), true, cx);
    });
    let (model, _) = updates.take();
    assert_eq!(model.model.as_deref(), Some("narrow"));
    assert_eq!(model.effort, None);
    let (speed, _) = updates.take();
    assert_eq!(speed.fast, Some(true));
}

#[gpui_kit::test]
fn new_session_speed_picks_the_row_and_the_made_session_takes_fast_mode(cx: &mut TestAppContext) {
    use nexus_workbench::event::Via;
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let updates = Updates::default();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::NewCode;
        let mut catalog = codex_effort_catalog();
        catalog.models.as_mut().unwrap()[1].fast = true;
        workspace.code_agents = vec![catalog];
        workspace.code_form.agent = SessionAgent::Codex;
        workspace.code_form.access = Some(crate::code_run::AgentAccess {
            subscriptions: true,
            answer: None,
        });
        workspace.code_form.via = Some(Via::Subscription);
        workspace.code_form.model = Some("wide".into());
        assert!(!workspace.form_fast(), "Speed starts at Standard");

        workspace.pick_panel_fast(&row("narrow"), true, cx);
        assert_eq!(workspace.code_form.model.as_deref(), Some("narrow"));
        assert!(workspace.form_fast());
        workspace.code_form.model = Some("wide".into());
        assert!(!workspace.form_fast(), "a model with no fast mode starts at Standard");
        workspace.code_form.model = Some("narrow".into());
        assert!(workspace.form_fast());

        workspace
            .code_state
            .run_fixtures
            .insert("project".into(), updates.runs());
        let new = crate::code_run::NewSession {
            project_id: "project".into(),
            agent: SessionAgent::Codex,
            model: Some("narrow".into()),
            permission_mode: "default".into(),
            effort: None,
            via: Via::Subscription,
            provider: None,
            worktree: false,
            review: None,
            base: None,
            text: "Fix the login".into(),
            attachments: Default::default(),
        };
        workspace.start_pending(new, None, window, cx);
        let draft = workspace
            .code_form
            .fast_start
            .clone()
            .expect("the started session takes fast mode");
        assert!(!workspace.code_form.fast, "Fast is for that session only");
        assert!(!workspace.form_fast(), "the next new session starts at Standard");

        workspace.code_state.run_fixtures.insert(ID.into(), updates.runs());
        workspace.on_code_events(
            vec![crate::code_run::CodeEvent::Created { draft, id: ID.into() }],
            window,
            cx,
        );
        assert_eq!(workspace.code_form.fast_start, None);
    });
    let (speed, _) = updates.take();
    assert_eq!((speed.thread_id.as_str(), speed.fast), (ID, Some(true)));
}
