//! What the model panel costs with OpenCode listing Gateway's whole catalog: one frame per search keystroke. Ignored
//! by default: run it with `cargo test -p nexus-desktop-gpui model_picker_cost -- --ignored --nocapture` and compare
//! the lines before and after a change. Timing in a debug build on a shared machine is rough.

use std::time::{Duration, Instant};

use crate::model::ModelChoice;
use crate::workspace::new_code::{CodeForm, LaunchMenu};
use crate::workspace::overlay::Overlay;
use crate::workspace::{Auth, View, Workspace};
use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};
use nexus_workbench::agent_models::Model;
use nexus_workbench::api::AgentInfo;
use nexus_workbench::event::SessionAgent;

/// About the size of production's catalog (54 models, 45 usable chat models on 2026-12-08), with room to grow.
const CATALOG: usize = 300;

fn catalog() -> usize {
    std::env::var("MODEL_PICKER_COST_CATALOG")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(CATALOG)
}

fn choice(ix: usize) -> ModelChoice {
    ModelChoice {
        id: format!("maker{}/model-{ix}", ix % 12),
        name: format!("Model {ix}"),
        maker: format!("maker{}", ix % 12),
        hint: None,
        usable: true,
        off: false,
        output_usd: None,
    }
}

fn agent(agent: SessionAgent, models: usize) -> AgentInfo {
    AgentInfo {
        agent,
        path: Some(format!("/fixture/{}", agent.as_str())),
        version: None,
        problem: None,
        models: Some(
            (0..models)
                .map(|ix| Model {
                    id: format!("{}-{ix}", agent.as_str()),
                    name: format!("{} {ix}", agent.as_str()),
                    efforts: Vec::new(),
                    synthetic_default: false,
                    resolved_id: None,
                    fast: false,
                })
                .collect(),
        ),
    }
}

/// A signed-in New session with Claude Code picked, OpenCode installed and Gateway's catalog read, the model panel open.
fn panel(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            crate::workspace::machine_source::MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.code_form = CodeForm::default();
        workspace.auth = Auth::SignedIn;
        workspace.view = View::NewCode;
        workspace.models = (0..catalog()).map(choice).collect();
        workspace.code_agents = vec![
            agent(SessionAgent::Claude, 8),
            agent(SessionAgent::Codex, 8),
            agent(SessionAgent::Opencode, 20),
        ];
        workspace.code_form.access = Some(crate::code_run::AgentAccess {
            subscriptions: true,
            answer: Some(serde_json::json!({ "agents": [] })),
        });
        workspace.code_form.agent = SessionAgent::Opencode;
        workspace.code_form.model = Some("maker3/model-3".into());
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
        workspace.prepare_model_search(window, cx);
        workspace.browse_all_models(cx);
        cx.notify();
    });
    cx.run_until_parked();
    (workspace, cx)
}

#[gpui_kit::test]
#[ignore = "a measurement, not a check"]
fn model_picker_cost_per_search_keystroke(cx: &mut TestAppContext) {
    let (workspace, cx) = panel(cx);
    let rows = workspace.update(cx, |workspace, cx| workspace.launch_rows(cx).len());
    let mut frames = Vec::new();
    for query in [
        "", "m", "mo", "mod", "mode", "model", "model ", "model 1", "model 12", "model 1", "model", "",
    ] {
        let start = Instant::now();
        workspace.update_in(cx, |workspace, window, cx| {
            let search = workspace.composer.state(cx).picker.search.clone();
            search.update(cx, |state, cx| state.set_value(query, window, cx));
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        frames.push(start.elapsed());
    }
    let start = Instant::now();
    for _ in 0..20 {
        workspace.update(cx, |workspace, cx| workspace.launch_panel(cx).rows.len());
    }
    println!("model_picker_cost launch_panel alone: {:?} each", start.elapsed() / 20);
    let start = Instant::now();
    for _ in 0..20 {
        workspace.update(cx, |workspace, cx| workspace.missing_panel_rows(cx).len());
    }
    println!(
        "model_picker_cost missing_panel_rows alone: {:?} each",
        start.elapsed() / 20
    );
    frames.sort();
    let total: Duration = frames.iter().sum();
    println!(
        "model_picker_cost {} Gateway models, {rows} rows browsed, {} keystrokes: median {:?}, max {:?}, mean {:?}",
        catalog(),
        frames.len(),
        frames[frames.len() / 2],
        frames[frames.len() - 1],
        total / frames.len() as u32,
    );
}
