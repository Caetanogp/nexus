use core::prelude::v1::test;

use gpui_kit::TestAppContext;
use nexus_workbench::allowance::{Login, plan_for};
use nexus_workbench::event::SessionAgent;

use super::local_of;
use crate::workspace::cloud_account_chip::login as new_session_login;
use crate::workspace::cloud_account_chip::tests::{approved, fixture, three};
use crate::workspace::usage_meter::PlanRead;

/// The email of the plan `login` reads among [`three`].
fn reads(login: Login<'_>) -> Option<String> {
    plan_for(&three(), SessionAgent::Claude, login, None).and_then(|plan| plan.email.clone())
}

#[test]
fn a_cloud_session_reads_the_plan_its_machine_token_was_approved_for() {
    let account = approved(true, &["a_2"]);
    let of = |primary: Option<&str>, selected: Option<&str>| {
        local_of(&account, primary, selected).map(|local| reads(Login::Of(local)))
    };
    let own = Some(Some("own@acme.dev".to_string()));
    let home = Some(Some("home@acme.dev".to_string()));
    assert_eq!(of(None, Some("c_2")), home);
    // The token every machine gets is the agent's own login's.
    assert_eq!(of(None, None), own);
    // A machine created on another account runs on it until a pick, and names the token every machine gets `c_0`.
    assert_eq!(of(Some("c_2"), None), home);
    assert_eq!(of(Some("c_2"), Some("c_0")), own);
    // Another device's token: unknown here, so no plan of this computer stands in for it.
    assert_eq!(of(None, Some("c_9")), None);
}

#[test]
fn a_new_session_reads_the_picked_account_else_the_active_one() {
    assert_eq!(reads(new_session_login(None)).as_deref(), Some("work@acme.dev"));
    assert_eq!(reads(new_session_login(Some(""))).as_deref(), Some("own@acme.dev"));
    assert_eq!(reads(new_session_login(Some("a_2"))).as_deref(), Some("home@acme.dev"));
}

/// The limit banner and gauge of a new cloud session read the plan of the account it starts on.
#[gpui_kit::test]
fn the_new_session_banner_follows_the_cloud_account_pick(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(approved(true, &["a_1", "a_2"]), cx);
    let shown = |pick: Option<&str>, on: bool, cx: &mut gpui_kit::VisualTestContext| {
        workspace.update(cx, |workspace, _| {
            workspace.cloud_ui.account_pick = pick.map(String::from);
            workspace.cloud_ui.on = on;
            match workspace.composer_plan() {
                Some((_, PlanRead::Read(plan), _)) => plan.and_then(|plan| plan.email.clone()),
                _ => None,
            }
        })
    };
    assert_eq!(shown(None, true, cx).as_deref(), Some("work@acme.dev"));
    assert_eq!(shown(Some("a_2"), true, cx).as_deref(), Some("home@acme.dev"));
    assert_eq!(shown(Some(""), true, cx).as_deref(), Some("own@acme.dev"));
    // This computer: the pick is for Cloud only.
    assert_eq!(shown(Some("a_2"), false, cx).as_deref(), Some("work@acme.dev"));
}
