use core::prelude::v1::test;

use nexus_workbench::allowance::{Login, plan_for};
use nexus_workbench::event::SessionAgent;

use super::local_of;
use crate::workspace::cloud_ready::tests::{approved, three};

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
