use super::{MissingRow, Workspace};
use crate::model::ModelChoice;
use crate::workspace::{Auth, View};
use gpui_kit::TestAppContext;
use nexus_workbench::api::AgentInfo;
use nexus_workbench::event::SessionAgent;
use std::sync::Arc;

/// The rows a search lists for a missing OpenCode: its Install row where it runs local sessions (macOS and Linux),
/// none where it does not (Windows), as `harness::offers_agent_on` says.
fn missing_opencode() -> Vec<MissingRow> {
    if SessionAgent::Opencode.supported_on_current_platform() {
        vec![MissingRow::Agent(SessionAgent::Opencode)]
    } else {
        Vec::new()
    }
}

fn choice(id: &str, name: &str) -> ModelChoice {
    ModelChoice {
        id: id.into(),
        name: name.into(),
        maker: "deepseek".into(),
        hint: None,
        usable: true,
        off: false,
        output_usd: None,
    }
}

fn info(agent: SessionAgent, path: Option<&str>) -> AgentInfo {
    AgentInfo {
        agent,
        path: path.map(str::to_string),
        version: None,
        models: None,
        problem: None,
    }
}

/// A new session on this computer: Claude Code installed, OpenCode missing, and Gateway's catalog `models`.
fn new_session(
    cx: &mut TestAppContext,
    auth: Auth,
    models: Vec<ModelChoice>,
) -> (gpui_kit::Entity<Workspace>, &mut gpui_kit::VisualTestContext) {
    cx.update(gpui_kit::init);
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            crate::workspace::machine_source::MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.code = None;
        workspace.runner = None;
        workspace.auth = auth;
        workspace.view = View::NewCode;
        workspace.cloud_ui.on = false;
        workspace.code_form.project = None;
        workspace.models = models;
        workspace.code_agents = vec![
            info(SessionAgent::Claude, Some("/fixture/claude")),
            info(SessionAgent::Opencode, None),
        ];
        workspace
    })
}

/// A new session where OpenCode is missing and Gateway lists DeepSeek.
#[gpui_kit::test]
fn a_search_finds_missing_opencode_by_a_gateway_model_and_the_panel_lists_no_other_state(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = new_session(
        cx,
        Auth::SignedIn,
        vec![
            choice("deepseek/deepseek-v4.1-flash-1017", "DeepSeek V4.1 Flash"),
            choice("zai/glm-5.3", "GLM 5.3"),
        ],
    );
    workspace.update_in(cx, |workspace, _, cx| {
        workspace
            .composer
            .edit(cx, |composer, _| composer.picker.query = "deepseek".into());
        assert_eq!(workspace.missing_panel_rows(cx), missing_opencode());
        assert!(
            workspace.launch_rows(cx).is_empty(),
            "no model row, so the panel shows this row where it would say \"No model matches.\""
        );

        workspace
            .composer
            .edit(cx, |composer, _| composer.picker.query = "glm".into());
        assert_eq!(workspace.missing_panel_rows(cx), missing_opencode());
    });
}

/// Signed out, Gateway's catalog is not OpenCode's: a search finds only agents whose name matches.
#[gpui_kit::test]
fn a_search_finds_missing_opencode_by_a_model_only_when_signed_in(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = new_session(
        cx,
        Auth::SignedOut { error: None },
        vec![choice("deepseek/deepseek-v4.1-flash-1017", "DeepSeek V4.1 Flash")],
    );
    workspace.update_in(cx, |workspace, _, cx| {
        workspace
            .composer
            .edit(cx, |composer, _| composer.picker.query = "deepseek".into());
        assert_eq!(workspace.missing_panel_rows(cx), Vec::new());
        workspace
            .composer
            .edit(cx, |composer, _| composer.picker.query = "opencode".into());
        assert_eq!(
            workspace.missing_panel_rows(cx),
            missing_opencode(),
            "its name still finds it where it runs"
        );
    });
}
