//! Onboarding's Project step opens what its button names: "Open <name>" opens the project its rows show as picked,
//! and "Start without a project" opens none. Headless: a scripted backend, no network, no credentials.

use std::sync::Arc;

use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};

use super::Step;
use crate::code::CodeProject;
use crate::workspace::navigation::test_backend::BackendProbe;
use crate::workspace::{Auth, View, Workspace, machine_source::MachineSource};

fn project(id: &str) -> CodeProject {
    CodeProject {
        id: id.into(),
        name: id.into(),
        branch: Some("main".into()),
        pinned: false,
        remotes: Vec::new(),
        sessions: Vec::new(),
        machine: None,
        added_at: 1,
        empty_workspace: false,
    }
}

/// A signed-in window on onboarding's Project step, with one project on this computer.
fn on_project_step<'a>(
    cx: &'a mut TestAppContext,
    backend: &BackendProbe,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let (_, events) = futures::channel::mpsc::unbounded();
        let (_, arrivals) = futures::channel::mpsc::unbounded();
        let mut workspace = Workspace::with_machine_source(
            Arc::new(backend.clone()),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace
    });
    workspace.update_in(cx, |workspace, _, _| {
        workspace.auth = Auth::SignedIn;
        workspace.view = View::Chat;
        workspace.projects = vec![project("web")];
        workspace.onboarding.reset_saved_state_for_test();
        workspace.begin_onboarding(Step::Project, false);
    });
    (workspace, cx)
}

#[gpui_kit::test]
fn open_name_opens_the_project_the_rows_show_as_picked(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = on_project_step(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        // The new-session form already names the project, so its row shows the check with no click.
        workspace.code_form.project = Some("web".into());
        assert_eq!(workspace.project_pick().as_deref(), Some("web"));
        // "Open web": the button passes `skipped` false because it names a project.
        workspace.onboarding_next(false, window, cx);

        assert!(!workspace.onboarding.active());
        assert!(
            matches!(workspace.view, View::NewCode),
            "the app opens on a new session"
        );
        assert_eq!(workspace.code_form.project.as_deref(), Some("web"));
    });
}

#[gpui_kit::test]
fn start_without_a_project_opens_none_even_after_a_click(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = on_project_step(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        // A click on the row, then "Start without a project".
        workspace.onboarding.flow.as_mut().unwrap().pick = Some("web".into());
        workspace.onboarding_next(true, window, cx);

        assert!(!workspace.onboarding.active());
        assert!(matches!(workspace.view, View::Chat), "no project opens");
        let state = workspace.onboarding.state.clone().expect("the flow's state is kept");
        assert_eq!(state.skipped, vec![Step::Project], "Project waits on the checklist");
    });
}

#[gpui_kit::test]
fn a_clicked_project_opens_when_the_flow_finishes(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = on_project_step(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.onboarding.flow.as_mut().unwrap().pick = Some("web".into());
        workspace.onboarding_next(false, window, cx);
        assert!(matches!(workspace.view, View::NewCode));
        assert_eq!(workspace.code_form.project.as_deref(), Some("web"));
    });
}
