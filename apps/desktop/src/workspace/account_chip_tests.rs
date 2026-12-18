use std::sync::Arc;

use nexus_workbench::event::{SessionAgent, Via};
use nexus_workbench::plans::{PlanUsage, read_claude};
use serde_json::json;

use super::{account_choices, left, next_account};
use crate::code_run::AgentAccess;
use crate::palette::{Palette, ThemeChoice};
use crate::workspace::new_code::LaunchMenu;
use crate::workspace::overlay::OverlaySlot as _;
use crate::workspace::{View, Workspace, machine_source::MachineSource};

fn login(account: Option<&str>, email: &str, session: f64, week: f64) -> PlanUsage {
    read_claude(
        account.map(String::from),
        &json!({"account": {"email": email, "subscriptionType": "Claude Max"}}),
        Some(&json!({
            "rate_limits_available": true,
            "rate_limits": {
                "five_hour": {"utilization": session},
                "seven_day": {"utilization": week},
            },
        })),
    )
}

#[test]
fn choices_are_signed_in_logins_one_per_email_keeping_the_active_one() {
    let mut twin = login(Some("a_2"), "ANA@acme.dev", 0., 0.);
    twin.active = true;
    let mut signed_out = login(Some("a_3"), "old@acme.dev", 0., 0.);
    signed_out.signed_in = false;
    let mut codex = login(None, "ana@codex.dev", 0., 0.);
    codex.agent = SessionAgent::Codex;
    let plans = vec![
        login(None, "ana@acme.dev", 0., 0.),
        login(Some("a_1"), "ana@home.dev", 0., 0.),
        twin,
        signed_out,
        codex,
    ];
    let choices: Vec<_> = account_choices(&plans, SessionAgent::Claude)
        .iter()
        .map(|plan| (plan.account.clone(), plan.active))
        .collect();
    // One row per email, in the probe's order. Of the two folders on ana@acme.dev, the one sessions start on stays, so
    // the menu checks it.
    assert_eq!(
        choices,
        [(Some("a_2".to_string()), true), (Some("a_1".to_string()), false)]
    );
    assert_eq!(account_choices(&plans, SessionAgent::Codex).len(), 1);
}

#[test]
fn next_account_steps_after_the_active_one_and_wraps() {
    let own = login(None, "own@acme.dev", 0., 0.);
    let mut work = login(Some("a_1"), "work@acme.dev", 0., 0.);
    let home = login(Some("a_2"), "home@acme.dev", 0., 0.);
    // One account: nothing to step to.
    assert_eq!(next_account(&[&own]), None);
    // None active: the chip shows the first, so the second is next.
    assert_eq!(next_account(&[&own, &work, &home]), Some(Some("a_1".into())));
    work.active = true;
    assert_eq!(next_account(&[&own, &work, &home]), Some(Some("a_2".into())));
    // The last wraps round to the first, the agent's own login.
    work.active = false;
    let mut last = home.clone();
    last.active = true;
    assert_eq!(next_account(&[&own, &work, &last]), Some(None));
}

#[test]
fn left_is_the_busiest_limit() {
    assert_eq!(left(&login(None, "ana@acme.dev", 20., 92.)), Some(8));
    let mut unknown = login(None, "ana@acme.dev", 0., 0.);
    unknown.limits.clear();
    assert_eq!(left(&unknown), None);
}

/// The chip shows for two signed-in plan accounts on this computer, and only then. A pick moves the check at once and
/// closes the menu; a save that fails says so and reads the accounts again.
#[gpui_kit::test]
fn the_chip_offers_the_accounts_and_a_pick_moves_the_check(cx: &mut gpui_kit::TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    cx.update(gpui_kit::init);
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        )
    });
    let palette = Palette::for_choice(ThemeChoice::Dark, gpui_kit::WindowAppearance::Dark);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace.view = View::NewCode;
        workspace.cloud_ui.on = false;
        workspace.code_form.agent = SessionAgent::Claude;
        workspace.code_form.via = Some(Via::Subscription);
        workspace.code_form.access = Some(AgentAccess {
            subscriptions: true,
            answer: None,
        });
        let mut own = login(None, "ana@acme.dev", 20., 40.);
        own.active = true;
        let two = vec![own.clone(), login(Some("a_9"), "ana@home.dev", 10., 92.)];

        // One account: nothing to pick.
        workspace.plan_probe.set_reading(Some(Ok(vec![own])));
        assert!(workspace.render_plan_chip(None, palette, cx).is_none());
        // Two: the chip shows.
        workspace.plan_probe.set_reading(Some(Ok(two)));
        assert!(workspace.render_plan_chip(None, palette, cx).is_some());
        // Paid through Nexus, the plan's account does not matter.
        workspace.code_form.via = Some(Via::Nexus);
        assert!(workspace.render_plan_chip(None, palette, cx).is_none());
        workspace.code_form.via = Some(Via::Subscription);
        // On Cloud before its setup is read, no account's cloud state is known.
        workspace.cloud_ui.on = true;
        assert!(workspace.render_plan_chip(None, palette, cx).is_none());
        workspace.cloud_ui.on = false;

        workspace.toggle_launch_menu(LaunchMenu::Account, window, cx);
        assert_eq!(workspace.overlay.launch_menu(), Some(LaunchMenu::Account));
        workspace.pick_account(Some("a_9".into()), cx);
        assert_eq!(workspace.overlay.launch_menu(), None, "a pick closes the menu");
        let Some(plans) = workspace.plan_probe.plans() else {
            panic!("the accounts stay while the pick saves");
        };
        let active: Vec<_> = plans.iter().map(|plan| plan.active).collect();
        assert_eq!(active, [false, true], "the check moves before the save lands");
    });
    // `a_9` has no folder on this computer: the save refuses it, says so, and the accounts are read again. The save runs
    // on its own OS thread (`subscriptions::off_thread`), which `run_until_parked` does not wait for, so wait for its
    // answer here: a slow disk on a CI runner otherwise checks before the save has answered.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        let answered = workspace.update(cx, |workspace, cx| workspace.composer.state(cx).note.is_some());
        if answered || std::time::Instant::now() > deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    workspace.update(cx, |workspace, cx| {
        assert!(workspace.composer.state(cx).note.is_some());
        assert!(workspace.plan_probe.reading().is_none());
    });
}

#[test]
fn the_switch_moves_before_the_save() {
    crate::pages::subscriptions::note_switching(SessionAgent::Codex, true);
    assert!(crate::pages::subscriptions::switching(SessionAgent::Codex));
    crate::pages::subscriptions::note_switching(SessionAgent::Codex, false);
    assert!(!crate::pages::subscriptions::switching(SessionAgent::Codex));
}
