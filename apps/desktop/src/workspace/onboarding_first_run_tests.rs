//! A new person's first run, as the window sees it: signed out on a computer with no saved state, the browser
//! sign-in, the code, the approval, then onboarding's three steps and the app. The account-free mode is off, as it is
//! for everyone without `NEXUS_BYO_PROVIDERS`. Headless: a scripted backend, no network, no credentials.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};

use super::layout_tests::OfflinePlanPage;
use crate::code::CodeProject;
use crate::gateway::Event;
use crate::onboarding::Step;
use crate::setup::{Fix, TerminalStep};
use crate::workspace::navigation::test_backend::BackendProbe;
use crate::workspace::{Auth, View, Workspace, machine_source::MachineSource};
use nexus_workbench::event::SessionAgent;

/// A signed-out window on a computer that never saved onboarding, with the sidebar the person left open.
fn signed_out<'a>(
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
    workspace.update_in(cx, |workspace, _, cx| {
        // The Plan step mounts an empty page instead of probing this computer's credentials.
        cx.set_global(OfflinePlanPage);
        workspace.local_mode.opt_in = Default::default();
        workspace.onboarding.reset_saved_state_for_test();
        workspace.org_scope.put_account(None, cx);
        workspace.sidebar.open = true;
        let before = std::mem::replace(&mut workspace.auth, Auth::SignedIn);
        workspace.auth = Auth::SignedOut { error: None };
        workspace.auth_moved(&before, cx);
    });
    (workspace, cx)
}

fn step(workspace: &Workspace) -> Option<Step> {
    workspace.onboarding.flow.as_ref().map(|flow| flow.step)
}

/// The browser sign-in up to its approval: Submit, the code, then Gateway's signed-in event.
fn sign_in(
    workspace: &mut Workspace,
    backend: &BackendProbe,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::Context<Workspace>,
) {
    workspace.submit_browser_sign_in(window, cx);
    assert!(matches!(workspace.auth, Auth::Checking), "Sign in waits for a code");
    assert!(backend.calls.lock().unwrap().contains(&"sign_in"));
    workspace.handle(
        Event::SignInCode {
            cancelled: Arc::new(AtomicBool::new(false)),
            user_code: "ABCD-EFGH".into(),
            link: "https://ui.test/app/device?code=ABCD-EFGH".into(),
            expires_in: 600.,
        },
        window,
        cx,
    );
    assert!(
        matches!(&workspace.auth, Auth::Waiting { user_code, .. } if user_code.as_ref() == "ABCD-EFGH"),
        "the window shows the code while the browser approves it"
    );
    workspace.handle(Event::SignedIn, window, cx);
    assert!(matches!(workspace.auth, Auth::SignedIn));
}

#[gpui_kit::test]
fn a_first_sign_in_walks_onboarding_into_the_app(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = signed_out(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(
            workspace.onboarding.first_run(),
            "the sign-in page is the flow's first step"
        );
        assert!(!workspace.onboarding.active());
        let toggles = workspace.sidebar.toggles;

        sign_in(workspace, &backend, window, cx);
        assert_eq!(step(workspace), Some(Step::Look), "a first sign-in starts at Look");
        assert_eq!(workspace.sidebar.toggles, toggles, "the sidebar waits for the flow");

        workspace.onboarding_next(false, window, cx);
        assert_eq!(step(workspace), Some(Step::Plan));
        workspace.onboarding_next(true, window, cx);
        assert_eq!(step(workspace), Some(Step::Project), "Plan can be skipped");
        workspace.onboarding_next(false, window, cx);

        assert!(!workspace.onboarding.active(), "the app arrives after the last step");
        assert!(!workspace.onboarding.first_run());
        assert!(workspace.onboarding.landing().is_some(), "the page rises in");
        assert_eq!(
            workspace.sidebar.toggles,
            toggles + 1,
            "the sidebar opens with its motion"
        );
        let state = workspace.onboarding.state.clone().expect("the flow's state is kept");
        assert!(state.done);
        assert_eq!(
            state.skipped,
            vec![Step::Plan],
            "the skipped step waits on the checklist"
        );
        assert!(state.checklist());
    });
}

#[gpui_kit::test]
fn the_next_sign_in_after_a_finished_flow_opens_the_app(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = signed_out(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        sign_in(workspace, &backend, window, cx);
        workspace.onboarding_later(window, cx);
        assert!(!workspace.onboarding.active(), "Set up later opens the app");

        // Signed out, then in again: the flow is done, so the app opens at once.
        let before = std::mem::replace(&mut workspace.auth, Auth::SignedOut { error: None });
        workspace.auth_moved(&before, cx);
        assert!(
            !workspace.onboarding.first_run(),
            "no progress bar over the next sign-in page"
        );
        let toggles = workspace.sidebar.toggles;
        sign_in(workspace, &backend, window, cx);
        assert!(!workspace.onboarding.active());
        assert_eq!(
            workspace.sidebar.toggles,
            toggles + 1,
            "the sidebar opens straight away"
        );
    });
}

#[gpui_kit::test]
fn a_flow_left_half_way_resumes_at_its_step_on_the_next_sign_in(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = signed_out(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        sign_in(workspace, &backend, window, cx);
        workspace.onboarding_next(false, window, cx);
        assert_eq!(step(workspace), Some(Step::Plan));

        // A sign-out on the Plan step: the flow goes, and its step is kept.
        let before = std::mem::replace(&mut workspace.auth, Auth::SignedOut { error: None });
        workspace.auth_moved(&before, cx);
        assert!(!workspace.onboarding.active());
        assert!(
            workspace.onboarding.first_run(),
            "the sign-in page still shows the flow's progress"
        );

        sign_in(workspace, &backend, window, cx);
        assert_eq!(step(workspace), Some(Step::Plan), "the flow resumes where it was left");
    });
}

#[gpui_kit::test]
fn a_good_exit_without_the_agent_keeps_the_plan_steps_terminal_on_screen(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = signed_out(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        sign_in(workspace, &backend, window, cx);
        workspace.onboarding_next(false, window, cx);
        let key: crate::setup::FixKey = "agents:codex".into();
        let install = crate::setup::agent::install_fix(SessionAgent::Codex, "echo installing");
        workspace.run_setup_fix(key.clone(), install, window, cx);
        assert!(workspace.onboarding.install_terminal().is_some());

        // Exit 0, and no Codex: failed, with the output still there to read.
        workspace.setup.found = Some(|_| false);
        workspace.fix_step_ended(key.clone(), true, Some(0), None, window, cx);
        assert!(matches!(
            crate::setup::state::run_state(&key, cx),
            Some(crate::setup::Run::Failed { .. })
        ));
        assert!(workspace.onboarding.install_terminal().is_some());
    });
}

#[gpui_kit::test]
fn an_install_that_exits_0_without_leaving_the_agent_failed_and_says_why(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = signed_out(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        sign_in(workspace, &backend, window, cx);
        let key: crate::setup::FixKey = "agents:codex".into();

        // `curl … | sh` ended 0 although curl got error 7: Codex is not there.
        workspace.setup.found = Some(|_| false);
        workspace.setup.installs.push((key.clone(), SessionAgent::Codex));
        let last = "curl: (7) Failed to connect to chatgpt.com port 443";
        workspace.fix_step_ended(key.clone(), true, Some(0), Some(last.into()), window, cx);
        let Some(crate::setup::Run::Failed { last, .. }) = crate::setup::state::run_state(&key, cx) else {
            panic!("a good exit without the agent is a failed install");
        };
        assert!(last.is_some_and(|text| text.contains("internet connection")));

        // The same exit with the agent there is done.
        workspace.setup.found = Some(|_| true);
        workspace.setup.installs.push((key.clone(), SessionAgent::Codex));
        workspace.fix_step_ended(key.clone(), true, Some(0), None, window, cx);
        assert!(!matches!(
            crate::setup::state::run_state(&key, cx),
            Some(crate::setup::Run::Failed { .. })
        ));
    });
}

#[gpui_kit::test]
fn the_project_picked_in_onboarding_opens_the_first_session_there(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = signed_out(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.projects = vec![CodeProject {
            id: "web".into(),
            name: "web".into(),
            branch: Some("main".into()),
            pinned: false,
            remotes: Vec::new(),
            sessions: Vec::new(),
            machine: None,
            added_at: 1,
            empty_workspace: false,
        }];
        sign_in(workspace, &backend, window, cx);
        workspace.onboarding_next(false, window, cx);
        workspace.onboarding_next(true, window, cx);
        assert_eq!(step(workspace), Some(Step::Project));
        // The project row's click.
        workspace.onboarding.flow.as_mut().unwrap().pick = Some("web".into());
        assert_eq!(workspace.project_pick().as_deref(), Some("web"));
        workspace.onboarding_next(false, window, cx);

        assert!(!workspace.onboarding.active());
        assert!(
            matches!(workspace.view, View::NewCode),
            "the app opens on a new session"
        );
        assert_eq!(
            workspace.code_form.project.as_deref(),
            Some("web"),
            "in the picked project"
        );
    });
}

#[gpui_kit::test]
fn an_install_on_the_plan_step_shows_its_terminal_there_and_not_in_a_hidden_side_pane(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = signed_out(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        sign_in(workspace, &backend, window, cx);
        workspace.onboarding_next(false, window, cx);
        assert_eq!(step(workspace), Some(Step::Plan));
        let side_open = workspace.side.open;

        let key = "agents:codex";
        let install = Fix::RunInTerminal(TerminalStep::new("echo installing"));
        workspace.run_setup_fix(key.into(), install, window, cx);
        assert!(
            workspace.onboarding.install_terminal().is_some(),
            "the install has a terminal"
        );
        assert_eq!(workspace.side.open, side_open, "the hidden side pane stays as it was");
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        cx.debug_bounds("onboarding-install").is_some(),
        "the terminal is on the Plan step"
    );

    workspace.update_in(cx, |workspace, window, cx| {
        // A failed install keeps its output on screen; a good one takes the terminal away.
        workspace.fix_step_ended("agents:codex".into(), false, Some(1), None, window, cx);
        assert!(workspace.onboarding.install_terminal().is_some());
        workspace.fix_step_ended("agents:codex".into(), true, Some(0), None, window, cx);
        assert!(workspace.onboarding.install_terminal().is_none());
    });
}
