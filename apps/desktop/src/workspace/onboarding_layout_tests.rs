use super::{FRAME, LOOK_WIDTH, PAGE_INSET, SCREEN_W, Step, Workspace, preview_screen_w, step_width};
use crate::workspace::gateway_chat::tests::{Probe, account, fixture};
use gpui_kit::{Global, TestAppContext, px};

pub(super) struct OfflinePlanPage;
impl Global for OfflinePlanPage {}

#[test]
fn narrow_desktop_steps_and_actions_fit_inside_the_gutters() {
    for width in [640., 720., 840., 984., 1280.] {
        for step in Step::ALL {
            assert!(step_width(step, px(width)) + 2. * PAGE_INSET <= width);
        }
    }
    let threshold = LOOK_WIDTH + 2. * PAGE_INSET;
    assert_eq!(step_width(Step::Look, px(threshold - 1.)), SCREEN_W + 2. * FRAME);
    assert_eq!(step_width(Step::Look, px(threshold)), LOOK_WIDTH);
    assert_eq!(preview_screen_w(px(threshold)), SCREEN_W);
    assert_eq!(preview_screen_w(px(420.)), 356.);
    assert_eq!(
        step_width(Step::Look, px(420.)),
        preview_screen_w(px(420.)) + 2. * FRAME
    );
}

#[gpui_kit::test]
fn a_resumed_plan_mounts_once_for_each_account(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    workspace.update_in(cx, |workspace, window, cx| {
        cx.set_global(OfflinePlanPage);
        workspace.org_scope.put_account(None, cx);
        workspace.begin_onboarding(Step::Plan, false);
        workspace.open_onboarding_pages(window, cx);
        assert!(workspace.onboarding.flow.as_ref().unwrap().plans.is_none());

        let data = crate::paths::test_root().join("resume-onboarding-plan");
        std::fs::create_dir_all(&data).unwrap();
        let (runner, _events) = crate::code_run::test_runner(data, "http://127.0.0.1:9|org-a");
        workspace.runner = Some(std::rc::Rc::new(runner));
        workspace.handle(crate::gateway::Event::Account(account("org-a", "person-a")), window, cx);
        let plan_id = |workspace: &Workspace| {
            workspace
                .onboarding
                .flow
                .as_ref()?
                .plans
                .as_ref()
                .map(|plan| plan.entity_id())
        };
        let mounted = plan_id(workspace).expect("resuming Plan loads the account's plans");
        workspace.handle(crate::gateway::Event::Account(account("org-a", "person-a")), window, cx);
        assert_eq!(plan_id(workspace), Some(mounted));

        workspace.handle(crate::gateway::Event::Account(account("org-a", "person-b")), window, cx);
        let changed = plan_id(workspace).expect("the next person gets a fresh Plan page");
        assert_ne!(changed, mounted);

        workspace.leave_org(cx);
        assert!(plan_id(workspace).is_none());
        workspace.handle(crate::gateway::Event::Account(account("org-b", "person-b")), window, cx);
        assert_ne!(
            plan_id(workspace).expect("the next organization gets a fresh Plan page"),
            changed
        );
    });
}

#[gpui_kit::test]
fn the_connect_list_is_built_on_every_way_into_the_step(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    workspace.update_in(cx, |workspace, window, cx| {
        cx.set_global(OfflinePlanPage);
        workspace.org_scope.put_account(None, cx);
        let list = |workspace: &Workspace| {
            workspace
                .onboarding
                .flow
                .as_ref()
                .and_then(|flow| flow.connect.as_ref().map(|page| page.entity_id()))
        };
        let step = |workspace: &Workspace| workspace.onboarding.flow.as_ref().map(|flow| flow.step);

        // A flow resumed at Connect while no account is there: the line waits, then the account builds the list.
        workspace.begin_onboarding(Step::Connect, false);
        workspace.open_onboarding_pages(window, cx);
        assert!(list(workspace).is_none(), "no account, no list");
        let data = crate::paths::test_root().join("resume-onboarding-connect");
        std::fs::create_dir_all(&data).unwrap();
        let (runner, _events) = crate::code_run::test_runner(data, "http://127.0.0.1:9|org-a");
        workspace.runner = Some(std::rc::Rc::new(runner));
        workspace.handle(crate::gateway::Event::Account(account("org-a", "person-a")), window, cx);
        let built = list(workspace).expect("the account arriving builds the list of a step that is open");

        // Plan, then Continue, with the account already there.
        workspace.begin_onboarding(Step::Plan, false);
        workspace.open_onboarding_pages(window, cx);
        assert!(list(workspace).is_none(), "Plan builds no list");
        workspace.onboarding_next(false, window, cx);
        assert_eq!(step(workspace), Some(Step::Connect));
        assert!(list(workspace).is_some(), "Continue from Plan builds the list");

        // Back from Project: the list is there, and built again when it was dropped.
        workspace.onboarding_next(false, window, cx);
        assert_eq!(step(workspace), Some(Step::Project));
        workspace.go_to(Step::Connect, window, cx);
        assert!(list(workspace).is_some(), "Back from Project shows the list");
        workspace.onboarding.forget_plans();
        workspace.go_to(Step::Project, window, cx);
        workspace.go_to(Step::Connect, window, cx);
        assert!(list(workspace).is_some(), "Back builds a dropped list");
        assert_ne!(list(workspace), Some(built), "a new flow has its own list");

        // The open-page hook, and the person menu's Set up Nexus.
        workspace.open_setup_at("setup/connect", window, cx);
        assert_eq!(step(workspace), Some(Step::Connect));
        assert!(list(workspace).is_some(), "setup/connect shows the list");
    });
}
