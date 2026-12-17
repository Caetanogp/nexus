use core::prelude::v1::test;
use std::sync::Arc;

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext};
use nexus_cloud::desktop::{ClaudeAccount, CloudAvailability, GithubAccount};
use nexus_desktop_core::settings::CloudClaudeAccount;
use nexus_workbench::event::{SessionAgent, Via};
use nexus_workbench::plans::{PlanUsage, read_claude};
use serde_json::json;

use super::{choices, chosen, picked};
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
fn the_active_account_comes_first_then_every_other_with_or_without_an_approval() {
    let ids = |own: bool, extras: &[&str]| -> Vec<(String, bool)> {
        choices(&three(), &approved(own, extras))
            .into_iter()
            .map(|choice| (choice.id, choice.ready))
            .collect()
    };
    let row = |id: &str, ready: bool| (id.to_string(), ready);
    assert_eq!(
        ids(true, &["a_1"]),
        [row("a_1", true), row("", true), row("a_2", false)]
    );
    // An account not allowed on Cloud yet is still offered: a pick asks for its approval.
    assert_eq!(ids(false, &[]), [row("a_1", false), row("", false), row("a_2", false)]);
}

#[test]
fn a_pick_no_longer_offered_falls_back_to_the_active_account() {
    let all = choices(&three(), &approved(true, &["a_1"]));
    assert_eq!(
        chosen(&all, Some("")).map(|choice| choice.name.as_str()),
        Some("own@acme.dev")
    );
    // An account that left this computer since the pick.
    assert_eq!(
        chosen(&all, Some("a_9")).map(|choice| choice.name.as_str()),
        Some("work@acme.dev")
    );
    assert_eq!(
        chosen(&all, None).map(|choice| choice.name.as_str()),
        Some("work@acme.dev")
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

#[gpui_kit::test]
fn the_chip_shows_only_for_a_cloud_start_on_the_plan_with_two_accounts(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(approved(true, &["a_1"]), cx);
    assert!(drawn(cx, "launch-cloud-account").is_some());
    let mut without = |change: fn(&mut Workspace)| {
        workspace.update(cx, |workspace, cx| {
            workspace.cloud_ui.on = true;
            workspace.code_form.via = Some(Via::Subscription);
            workspace.cloud_ui.account = Some(Ok(approved(true, &["a_1"])));
            change(workspace);
            cx.notify();
        });
        drawn(cx, "launch-cloud-account").is_none()
    };
    assert!(without(|workspace| workspace.cloud_ui.on = false));
    assert!(without(|workspace| workspace.code_form.via = Some(Via::Nexus)));
    // One Claude account here: nothing to pick, approved or not.
    assert!(without(|workspace| {
        let one = three().into_iter().filter(|plan| plan.active).collect();
        workspace.plan_probe.set_reading(Some(Ok(one)));
    }));
}

#[gpui_kit::test]
fn a_pick_holds_for_the_start_and_the_active_account_is_no_pick(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(approved(true, &["a_1"]), cx);
    let pick = |cx: &mut VisualTestContext, row: &'static str| {
        let chip = drawn(cx, "launch-cloud-account").expect("the chip");
        cx.simulate_click(chip.center(), Modifiers::none());
        let row = drawn(cx, row).expect("the account's row");
        cx.simulate_click(row.center(), Modifiers::none());
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| picked(workspace))
    };
    assert_eq!(workspace.read_with(cx, |workspace, _| picked(workspace)), None);
    assert_eq!(pick(cx, "launch-cloud-account-1").as_deref(), Some(""));
    assert_eq!(pick(cx, "launch-cloud-account-0"), None);
}
