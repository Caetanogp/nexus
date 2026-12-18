use core::prelude::v1::test;
use std::sync::Arc;

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext};
use nexus_cloud::desktop::{ClaudeAccount, CloudAvailability, GithubAccount};
use nexus_desktop_core::settings::CloudClaudeAccount;
use nexus_workbench::event::{SessionAgent, Via};
use nexus_workbench::plans::{PlanUsage, read_claude};
use serde_json::json;

use super::{OnCloud, on_cloud};
use crate::cloud::CloudAccount;
use crate::code_run::AgentAccess;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{Auth, View, Workspace};

fn login(account: Option<&str>, email: &str, active: bool) -> PlanUsage {
    let mut plan = read_claude(
        account.map(String::from),
        &json!({"account": {"email": email, "subscriptionType": "Claude Max"}}),
        None,
    );
    plan.active = active;
    plan
}

/// The cloud setup with the own login approved when `own`, and an approval for each plan account in `extras`.
pub(in crate::workspace) fn approved(own: bool, extras: &[&str]) -> CloudAccount {
    CloudAccount {
        availability: CloudAvailability {
            available: true,
            reason: None,
        },
        claude: ClaudeAccount {
            connected: own,
            hint: None,
            saved_at: None,
        },
        claude_accounts: extras
            .iter()
            .map(|local| CloudClaudeAccount {
                id: local.replace('a', "c"),
                label: "Saved".into(),
                hint: String::new(),
                saved_at: 1,
                local: Some(local.to_string()),
            })
            .collect(),
        github: GithubAccount {
            connected: true,
            user: None,
            saved_at: None,
            via: None,
        },
    }
}

pub(in crate::workspace) fn three() -> Vec<PlanUsage> {
    vec![
        login(None, "own@acme.dev", false),
        login(Some("a_1"), "work@acme.dev", true),
        login(Some("a_2"), "home@acme.dev", false),
    ]
}

#[test]
fn an_account_is_ready_with_an_approval_and_waits_only_while_its_own_approval_runs() {
    let setup = approved(true, &["a_1"]);
    let [own, work, home] = three().try_into().expect("three logins");
    assert_eq!(on_cloud(&setup, &own, None), OnCloud::Ready);
    assert_eq!(on_cloud(&setup, &work, None), OnCloud::Ready);
    assert_eq!(on_cloud(&setup, &home, None), OnCloud::NotSetUp);
    assert_eq!(on_cloud(&setup, &home, Some((Some("a_2"), false))), OnCloud::SettingUp);
    // Another account's approval, or this one's that failed: Set up again.
    assert_eq!(on_cloud(&setup, &home, Some((Some("a_1"), false))), OnCloud::NotSetUp);
    assert_eq!(on_cloud(&setup, &home, Some((Some("a_2"), true))), OnCloud::NotSetUp);
    // The agent's own login is account None, not every account.
    assert_eq!(
        on_cloud(&approved(false, &[]), &own, Some((None, false))),
        OnCloud::SettingUp
    );
}

/// New session on Cloud, paid by the person's Claude plan, with `account` as the cloud setup.
pub(in crate::workspace) fn fixture(
    account: CloudAccount,
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, &mut VisualTestContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    cx.update(gpui_kit::init);
    crate::workspace::cloud_view::set_cloud_for_test(true);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let source = MachineSource::isolated();
        let mut workspace =
            Workspace::with_machine_source(Arc::new(gateway), events, arrivals, false, source, window, cx);
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        workspace
    });
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        workspace.set_view(View::NewCode, cx);
        // No project: a cloud start with a project needs its repository picked first.
        workspace.code_form.plain = true;
        workspace.code_form.agent = SessionAgent::Claude;
        workspace.code_form.set_via(Some(Via::Subscription));
        workspace.code_form.access = Some(AgentAccess {
            subscriptions: true,
            answer: None,
        });
        workspace.plan_probe.set_reading(Some(Ok(three())));
        workspace.cloud_ui.on = true;
        workspace.cloud_ui.account = Some(Ok(account));
        cx.notify();
    });
    (workspace, cx)
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector)
}

/// On Cloud the gauge lists this computer's plan accounts: two of them, or one that is not set up on Cloud yet.
#[gpui_kit::test]
fn the_gauge_lists_accounts_on_cloud_for_two_or_one_to_set_up(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(approved(true, &["a_1"]), cx);
    assert!(drawn(cx, "gauge").is_some());
    let mut shown = |change: &dyn Fn(&mut Workspace)| {
        workspace.update(cx, |workspace, cx| {
            workspace.code_form.via = Some(Via::Subscription);
            workspace.plan_probe.set_reading(Some(Ok(three())));
            workspace.cloud_ui.account = Some(Ok(approved(true, &["a_1"])));
            change(workspace);
            cx.notify();
        });
        workspace.read_with(cx, |workspace, _| !workspace.chip_accounts().is_empty())
    };
    assert!(!shown(&|workspace| workspace.code_form.via = Some(Via::Nexus)));
    let only_work = |workspace: &mut Workspace| {
        let one = three().into_iter().filter(|plan| plan.active).collect();
        workspace.plan_probe.set_reading(Some(Ok(one)));
    };
    // One account that works on Cloud: nothing to pick.
    assert!(!shown(&only_work));
    // One account not set up on Cloud: the gauge offers its Set up.
    assert!(shown(&|workspace| {
        only_work(workspace);
        workspace.cloud_ui.account = Some(Ok(approved(true, &[])));
    }));
}

/// A row not set up on Cloud can't be picked: a click on it moves no check, and its Set up shows.
#[gpui_kit::test]
fn an_account_not_on_cloud_is_greyed_out_with_set_up(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(approved(true, &["a_1"]), cx);
    let chip = drawn(cx, "gauge").expect("the gauge");
    cx.simulate_click(chip.center(), Modifiers::none());
    // Rows follow the probe's order: own, work, home. Only home has no approval.
    assert!(drawn(cx, "launch-account-2-setup").is_some());
    assert!(drawn(cx, "launch-account-0-setup").is_none());
    let home = drawn(cx, "launch-account-2").expect("home's row");
    cx.simulate_click(
        home.origin + gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.)),
        Modifiers::none(),
    );
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.is_active_account(Some("a_1")), "the check stays on work");
    });
}
