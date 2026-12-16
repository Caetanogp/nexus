//! OpenCode's rows in the model panel: Gateway's catalog under Gateway beside its own providers' models under Your
//! plans, for a new session, and the route a pick of either sets.

use super::{RowSets, gateway_models, pick_via, row_sets, split_rows};
use crate::model::ModelChoice;
use crate::workspace::code_picker::Source;
use crate::workspace::new_code::{CodeForm, LaunchMenu, LaunchRow};
use crate::workspace::overlay::Overlay;
use crate::workspace::{Auth, View, Workspace, machine_source::MachineSource};
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use nexus_workbench::agent_models::Model;
use nexus_workbench::api::AgentInfo;
use nexus_workbench::event::{SessionAgent, Via};
use std::sync::Arc;

const DEEPSEEK: &str = "deepseek/deepseek-v4.1-flash-1017";
const GLM: &str = "zai/glm-5.3";
/// One of OpenCode's own provider's models: Gateway does not list it.
const OWN: &str = "acme/coder-1";

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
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

fn choice(id: &str, usable: bool) -> ModelChoice {
    ModelChoice {
        id: id.into(),
        name: format!("{id} name"),
        maker: "maker".into(),
        hint: None,
        usable,
        off: false,
        output_usd: None,
    }
}

fn model(id: &str) -> Model {
    Model {
        id: id.into(),
        name: id.into(),
        efforts: Vec::new(),
        synthetic_default: false,
        resolved_id: None,
        fast: false,
    }
}

fn ids(models: &[Model]) -> Vec<&str> {
    models.iter().map(|model| model.id.as_str()).collect()
}

fn agent(agent: SessionAgent, models: &[&str]) -> AgentInfo {
    AgentInfo {
        agent,
        path: Some(format!("/fixture/{}", agent.as_str())),
        version: None,
        problem: None,
        models: Some(models.iter().map(|id| model(id)).collect()),
    }
}

#[test]
fn gateway_rows_are_the_usable_models_without_auto() {
    let rows = gateway_models(&[
        choice(crate::model::AUTO, true),
        choice(GLM, true),
        choice("anthropic/claude-opus-4.6", false),
        choice("deepseek/deepseek-v4.1-flash", true),
    ]);
    assert_eq!(ids(&rows), [GLM, "deepseek/deepseek-v4.1-flash"]);
    assert_eq!(rows[0].name, format!("{GLM} name"));
    assert!(rows.iter().all(|row| row.efforts.is_empty()));
}

#[test]
fn a_new_signed_in_session_with_gateway_read_lists_both_row_sets() {
    assert_eq!(row_sets(true, true, true, true, true), RowSets::Both);
    for (new_session, offered, signed_in, catalog, plans) in [
        (false, true, true, true, true),
        (true, false, true, true, true),
        (true, true, false, true, true),
        (true, true, true, false, true),
        // Plans off: OpenCode runs only on the budget, so its own providers' rows would launch nothing.
        (true, true, true, true, false),
    ] {
        assert_eq!(
            row_sets(new_session, offered, signed_in, catalog, plans),
            RowSets::Route,
            "{new_session} {offered} {signed_in} {catalog} {plans}"
        );
    }
}

#[test]
fn an_id_both_sets_list_belongs_to_the_route_that_runs_now() {
    let own = vec![model(GLM), model("deepseek/deepseek-v4.1-flash")];
    let gateway = vec![model(GLM), model("moonshot/kimi-k3")];
    let (own_rows, gateway_rows) = split_rows(own.clone(), gateway.clone(), Via::Nexus);
    assert_eq!(ids(&own_rows), ["deepseek/deepseek-v4.1-flash"]);
    assert_eq!(ids(&gateway_rows), [GLM, "moonshot/kimi-k3"]);
    let (own_rows, gateway_rows) = split_rows(own, gateway, Via::Subscription);
    assert_eq!(ids(&own_rows), [GLM, "deepseek/deepseek-v4.1-flash"]);
    assert_eq!(
        ids(&gateway_rows),
        ["moonshot/kimi-k3"],
        "the plan's set keeps a shared id"
    );
}

#[test]
fn a_pick_sets_who_pays_by_the_group_it_came_from() {
    let opencode = SessionAgent::Opencode;
    assert_eq!(pick_via(opencode, RowSets::Both, Source::Gateway), Some(Via::Nexus));
    assert_eq!(
        pick_via(opencode, RowSets::Both, Source::Plans),
        Some(Via::Subscription)
    );
    // One set only, and another agent's rows, leave who pays as it is.
    assert_eq!(pick_via(opencode, RowSets::Route, Source::Gateway), None);
    assert_eq!(pick_via(SessionAgent::Claude, RowSets::Both, Source::Plans), None);
}

#[gpui_kit::test]
fn a_gateway_model_is_an_opencode_row_and_its_pick_makes_the_budget_pay(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.code_form = CodeForm::default();
        workspace.auth = Auth::SignedIn;
        workspace.view = View::NewCode;
        workspace.models = vec![choice(DEEPSEEK, true), choice(GLM, true)];
        workspace.code_agents = vec![
            agent(SessionAgent::Claude, &["sonnet"]),
            agent(SessionAgent::Opencode, &[GLM, OWN]),
        ];
        // OpenCode's route is its plan by default: an answer with no OpenCode entry (an older Gateway) leaves Gateway
        // unavailable for it, and the plan can run (`AgentAccess::default_via`).
        workspace.code_form.access = Some(crate::code_run::AgentAccess {
            subscriptions: true,
            answer: Some(serde_json::json!({ "agents": [] })),
        });
        workspace.code_form.agent = SessionAgent::Claude;
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);

        workspace
            .composer
            .edit(cx, |composer, _| composer.picker.query = "deepseek".into());
        let deepseek = LaunchRow {
            agent: SessionAgent::Opencode,
            model: Some(DEEPSEEK.into()),
        };
        // Where OpenCode runs no local sessions (Windows), the picker offers none of its rows, and a pick of one
        // changes nothing.
        if !SessionAgent::Opencode.supported_on_current_platform() {
            assert!(workspace.launch_rows(cx).is_empty(), "no OpenCode row here");
            workspace.pick_model_row(deepseek, window, cx);
            assert_eq!(workspace.code_form.agent, SessionAgent::Claude);
            return;
        }
        assert_eq!(
            workspace.launch_rows(cx),
            std::slice::from_ref(&deepseek),
            "one OpenCode row"
        );

        workspace.pick_model_row(deepseek.clone(), window, cx);
        assert_eq!(workspace.code_form.agent, SessionAgent::Opencode);
        assert_eq!(workspace.code_form.effective_via(), Via::Nexus);
        assert_eq!(
            workspace
                .new_session("plain".into(), "hello".into(), Default::default())
                .model
                .as_deref(),
            Some(DEEPSEEK)
        );

        // Browsing lists both of its sets, the budget's rows under Gateway.
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        workspace.browse_all_models(cx);
        let panel = workspace.launch_panel(cx);
        // The group a listed row sits under: the last group that starts at or before it.
        let group_of = |row: &LaunchRow| {
            let at = panel.rows.iter().position(|listed| listed == row)?;
            panel
                .groups
                .iter()
                .rev()
                .find(|(_, start)| *start <= at)
                .map(|(source, _)| *source)
        };
        let glm = LaunchRow {
            agent: SessionAgent::Opencode,
            model: Some(GLM.into()),
        };
        let own = LaunchRow {
            agent: SessionAgent::Opencode,
            model: Some(OWN.into()),
        };
        assert_eq!(group_of(&deepseek), Some(Source::Gateway));
        assert_eq!(
            panel.rows.iter().filter(|row| **row == glm).count(),
            1,
            "an id both sets list is listed once"
        );
        // A shared id belongs to the route that pays: on the budget, Gateway's set lists it.
        assert_eq!(group_of(&glm), Some(Source::Gateway));
        assert_eq!(group_of(&own), Some(Source::Plans));

        // A row of its own providers, picked while the budget pays, makes its plan pay.
        workspace.pick_model_row(own, window, cx);
        assert_eq!(workspace.code_form.effective_via(), Via::Subscription);
        assert_eq!(
            workspace
                .new_session("plain".into(), "hello".into(), Default::default())
                .model
                .as_deref(),
            Some(OWN)
        );
    });
}

fn cloud_form(workspace: &mut Workspace) {
    workspace.auth = Auth::SignedIn;
    workspace.view = View::NewCode;
    workspace.cloud_ui.on = true;
    workspace.code_form = CodeForm::default();
    workspace.code_form.access = Some(crate::code_run::AgentAccess {
        subscriptions: true,
        answer: Some(serde_json::json!({"agents":[{"agent":"opencode","routes":[
            {"route":"gateway","access":"byok","available":true}
        ]}]})),
    });
    workspace.code_form.agent = SessionAgent::Opencode;
    workspace.code_form.model = Some(OWN.into());
    workspace.code_form.set_via(Some(Via::Subscription));
    workspace.code_agents = vec![agent(SessionAgent::Opencode, &[OWN, GLM, "blocked"])];
    let mut blocked = choice("blocked", false);
    blocked.off = true;
    workspace.models = vec![choice(GLM, true), choice(DEEPSEEK, true), blocked];
}

fn row(id: &str) -> LaunchRow {
    LaunchRow {
        agent: SessionAgent::Opencode,
        model: Some(id.into()),
    }
}

#[gpui_kit::test]
fn cloud_opencode_lists_only_gateway_models_without_changing_the_saved_pick(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        cloud_form(workspace);
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        workspace.browse_all_models(cx);
        let models = workspace.agent_catalog(SessionAgent::Opencode);
        assert_eq!(ids(&models), [GLM, DEEPSEEK]);
        workspace
            .composer
            .edit(cx, |composer, _| composer.picker.query = OWN.into());
        assert!(workspace.launch_rows(cx).is_empty());
        workspace.pick_launch_row(row(OWN), window, cx);
        workspace.pick_launch_row(row("blocked"), window, cx);
        assert_eq!(workspace.code_form.model.as_deref(), Some(OWN));
        assert_eq!(workspace.code_form.effective_via(), Via::Subscription);
        workspace
            .composer
            .edit(cx, |composer, _| composer.picker.query = GLM.into());
        let panel = workspace.launch_panel(cx);
        assert_eq!(panel.groups, [(Source::Gateway, 0)]);
        assert_eq!(panel.rows, [row(GLM)]);
        workspace.pick_model_row(row(GLM), window, cx);
        assert_eq!(workspace.code_form.effective_via(), Via::Nexus);
        assert_eq!(workspace.form_launch_model().as_deref(), Some(GLM));
    });
}

#[gpui_kit::test]
fn cloud_opencode_shortcuts_skip_local_and_blocked_favorites(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        cloud_form(workspace);
        let default = LaunchRow {
            agent: SessionAgent::Opencode,
            model: None,
        };
        workspace.code_form.toggle_favorite(&default);
        workspace.pick_launch_row(default, window, cx);
        assert_eq!(workspace.code_form.model.as_deref(), Some(OWN));
        for id in [OWN, "blocked", DEEPSEEK] {
            workspace.code_form.toggle_favorite(&row(id));
        }
        // The form reads only favorites supported on this platform.
        if !SessionAgent::Opencode.supported_on_current_platform() {
            assert!(!workspace.pick_favorite(0, window, cx));
            return;
        }
        assert_eq!(workspace.launch_panel(cx).starred, 1);
        assert!(workspace.pick_favorite(0, window, cx));
        assert_eq!(workspace.code_form.effective_via(), Via::Nexus);
        assert_eq!(workspace.form_launch_model().as_deref(), Some(DEEPSEEK));
        workspace.models.clear();
        assert!(!workspace.pick_favorite(0, window, cx));
        assert!(workspace.agent_catalog(SessionAgent::Opencode).is_empty());
        assert_eq!(workspace.code_form.favorites().len(), 4);
    });
}

#[gpui_kit::test]
fn cloud_opencode_keeps_locked_models_visible_but_not_pickable(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        cloud_form(workspace);
        workspace.models.retain(|model| model.off);
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        workspace.browse_all_models(cx);
        assert_eq!(workspace.launch_list(cx).blocked.len(), 1);
        assert!(
            !workspace
                .launch_rows(cx)
                .iter()
                .any(|row| row.agent == SessionAgent::Opencode)
        );
        workspace.models.push(choice(GLM, true));
        workspace.code_form.access.as_mut().unwrap().answer = Some(serde_json::json!({"agents":[{
            "agent":"opencode","routes":[{"route":"gateway","available":false}]
        }]}));
        workspace.pick_launch_row(row(GLM), window, cx);
        assert_eq!(workspace.code_form.effective_via(), Via::Subscription);
        assert_eq!(workspace.code_form.model.as_deref(), Some(OWN));
    });
}

#[gpui_kit::test]
fn cloud_opencode_does_not_check_a_plan_model_as_a_gateway_pick(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        cloud_form(workspace);
        workspace.code_form.model = Some(GLM.into());
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        workspace.browse_all_models(cx);
        let picked = |workspace: &Workspace, cx: &gpui_kit::App| {
            workspace.launch_list(cx).picked[&SessionAgent::Opencode].clone()
        };
        assert_eq!(picked(workspace, cx), None);
        assert_eq!(workspace.code_form.model.as_deref(), Some(GLM));
        workspace.pick_model_row(row(GLM), window, cx);
        assert_eq!(picked(workspace, cx).as_deref(), Some(GLM));
        assert_eq!(workspace.code_form.effective_via(), Via::Nexus);
    });
}

#[gpui_kit::test]
fn cloud_opencode_validates_the_launch_while_access_loads(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update(cx, |workspace, _| {
        cloud_form(workspace);
        workspace.code_form.set_via(Some(Via::Nexus));
        workspace.code_form.access = None;
        workspace.code_form.model = Some("blocked".into());
        assert_eq!(workspace.form_launch_model(), None);
        assert_eq!(workspace.code_form.model.as_deref(), Some("blocked"));
        assert!(workspace.agent_catalog(SessionAgent::Opencode).is_empty());
    });
}

#[gpui_kit::test]
fn cloud_opencode_cycle_does_not_select_a_refused_plan_model(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        cloud_form(workspace);
        workspace.on_cycle_model(&crate::workspace::session_keys::CycleModel, window, cx);
        assert_eq!(workspace.code_form.model.as_deref(), Some(OWN));
        assert_eq!(workspace.code_form.effective_via(), Via::Subscription);
        workspace.code_form.set_via(Some(Via::Nexus));
        workspace.code_form.model = Some(GLM.into());
        for _ in 0..4 {
            workspace.on_cycle_model(&crate::workspace::session_keys::CycleModel, window, cx);
            assert!(matches!(workspace.code_form.model.as_deref(), Some(GLM | DEEPSEEK)));
        }
    });
}

#[gpui_kit::test]
fn an_open_session_lists_only_the_route_it_runs(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.code_form = CodeForm::default();
        workspace.auth = Auth::SignedIn;
        workspace.view = View::NewCode;
        workspace.models = vec![choice(DEEPSEEK, true), choice(GLM, true)];
        workspace.code_agents = vec![agent(SessionAgent::Opencode, &[GLM])];
        workspace.code_form.access = Some(crate::code_run::AgentAccess {
            subscriptions: true,
            answer: Some(serde_json::json!({ "agents": [] })),
        });
        workspace.code_form.agent = SessionAgent::Opencode;
        // The chat's panel is an open session: OpenCode keeps the route it runs on, its plan.
        workspace.view = View::Chat;
        assert_eq!(workspace.opencode_sets(), RowSets::Route);
        assert!(
            workspace
                .agent_catalog(SessionAgent::Opencode)
                .iter()
                .all(|row| row.id != DEEPSEEK)
        );
        // An open Code session keeps its route's rows too, with its model menu closed.
        workspace.view = View::Code(crate::workspace::code_view::new_code_view("open".into(), window, cx));
        assert_eq!(workspace.opencode_sets(), RowSets::Route);
        // A new session lists both sets where OpenCode runs local sessions, and only its route's set elsewhere.
        workspace.view = View::NewCode;
        let here = SessionAgent::Opencode.supported_on_current_platform();
        assert_eq!(
            workspace.opencode_sets(),
            if here { RowSets::Both } else { RowSets::Route }
        );
        assert_eq!(
            workspace
                .agent_catalog(SessionAgent::Opencode)
                .iter()
                .any(|row| row.id == DEEPSEEK),
            here
        );
    });
}

/// A new session with OpenCode picked on a Gateway model, plans allowed: the state the chip and the launch read.
fn opencode_on_deepseek(
    workspace: &mut Workspace,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::Context<Workspace>,
) {
    workspace.code_form = CodeForm::default();
    workspace.auth = Auth::SignedIn;
    workspace.view = View::NewCode;
    workspace.models = vec![choice(DEEPSEEK, true), choice(GLM, true)];
    workspace.code_agents = vec![
        agent(SessionAgent::Claude, &["sonnet"]),
        agent(SessionAgent::Opencode, &[GLM, OWN]),
    ];
    workspace.code_form.access = Some(crate::code_run::AgentAccess {
        subscriptions: true,
        answer: Some(serde_json::json!({ "agents": [] })),
    });
    workspace.code_form.agent = SessionAgent::Claude;
    workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
    workspace.prepare_model_search(window, cx);
    let deepseek = LaunchRow {
        agent: SessionAgent::Opencode,
        model: Some(DEEPSEEK.into()),
    };
    workspace.pick_model_row(deepseek, window, cx);
}

/// Who pays moves to OpenCode's plan after a Gateway model was picked: the plan cannot run that model, so the chip and
/// the launch agree on the model the plan runs instead, never the Gateway model the launch would drop.
#[gpui_kit::test]
fn a_plan_pick_after_a_gateway_model_shows_the_model_the_launch_runs(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        opencode_on_deepseek(workspace, window, cx);
        if !SessionAgent::Opencode.supported_on_current_platform() {
            assert_eq!(workspace.code_form.agent, SessionAgent::Claude, "no OpenCode row here");
            return;
        }
        assert_eq!(workspace.form_launch_model().as_deref(), Some(DEEPSEEK));
        workspace.code_form.set_via(Some(Via::Subscription));
        let launched = workspace
            .new_session("plain".into(), "hello".into(), Default::default())
            .model;
        assert_eq!(launched, None, "the plan does not run DeepSeek: OpenCode's default");
        let chip = workspace.launch_chip_model();
        let models = workspace.agent_catalog(SessionAgent::Opencode);
        let deepseek_name = models
            .iter()
            .find(|model| model.id == DEEPSEEK)
            .map_or_else(|| DEEPSEEK.to_string(), |model| model.name.clone());
        assert!(
            chip != deepseek_name && chip != DEEPSEEK,
            "the chip names the default that launches, not {chip:?}"
        );
    });
}

/// Model cycling (Mod+Shift+M) on OpenCode steps through the models its route runs, so it never lands on one the launch
/// drops.
#[gpui_kit::test]
fn cycling_opencode_models_stays_on_its_route(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        opencode_on_deepseek(workspace, window, cx);
        if !SessionAgent::Opencode.supported_on_current_platform() {
            return;
        }
        workspace.close_launch_menu(cx);
        let gateway: Vec<String> = gateway_models(&workspace.models)
            .into_iter()
            .map(|model| model.id)
            .collect();
        for _ in 0..4 {
            workspace.on_cycle_model(&crate::workspace::session_keys::CycleModel, window, cx);
            let model = workspace.code_form.model.clone();
            assert!(
                model.as_ref().is_none_or(|id| gateway.contains(id)),
                "{model:?} is not a Gateway model, and the budget runs only those"
            );
            assert_eq!(workspace.form_launch_model(), model);
        }
    });
}
