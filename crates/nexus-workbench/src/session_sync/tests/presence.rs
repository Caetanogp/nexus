//! What the Devices page says about phone control: why the phone can't see this computer, from the last presence it
//! published, and the devices that can control it.
use super::*;
use crate::session_sync::control::Hindrance;

#[test]
fn the_devices_page_says_why_the_phone_cant_see_this_computer() {
    let f = Fixture::new();
    f.backend.controls.store(true, Ordering::SeqCst);
    let me = f.backend.identity.clone();
    let presence = || f.wb.code_control().expect("settings").presence;
    assert_eq!(presence(), None, "nothing published yet");

    f.wb.note_presence(&me, Err(super::super::gateway::UNREACHABLE.into()));
    assert_eq!(
        presence().as_deref(),
        Some("Your phone can't see this computer. Nexus Gateway can't be reached. Nexus tries again every 15 seconds.")
    );
    f.wb.note_presence(&me, Err(crate::computer::TIMED_OUT.into()));
    assert!(presence().is_some_and(|text| text.contains("can't be reached")));

    // Refused by the directory: the reason the backend found, in the switch's words.
    *f.backend.hindrance.lock().expect("hindrance") = Some(Hindrance::NotTrusted);
    f.wb.note_presence(&me, Err(super::super::trust::NOT_TRUSTED.into()));
    assert_eq!(
        presence().as_deref(),
        Some(
            "Your phone can't see this computer. This computer isn't a trusted device yet. Approve it from a device \
             you trust."
        )
    );
    *f.backend.hindrance.lock().expect("hindrance") = None;
    f.wb.note_presence(&me, Err(super::super::trust::APPROVER_UNCONFIRMED.into()));
    assert!(presence().is_some_and(|text| text.ends_with("Confirm this computer's approver by its code first.")));

    // Gateway refused the presence itself: its status and code, nothing else.
    f.wb.note_presence(
        &me,
        Err("session sync: Gateway refused the call (403 computer_scope_mismatch)".into()),
    );
    assert_eq!(
        presence().as_deref(),
        Some(
            "Your phone can't see this computer. Nexus Gateway refused it (403 computer_scope_mismatch). Nexus tries \
             again every 15 seconds."
        )
    );

    // Published, with Remote control off here: the phone sees it off.
    f.wb.note_presence(&me, Ok(false));
    assert!(presence().is_some_and(|text| text.contains("Remote control off")));
    // On here and published on: nothing to say.
    f.wb.set_code_control(true).expect("on");
    f.wb.note_presence(&me, Ok(true));
    assert_eq!(presence(), None);

    // Another account's presence says nothing about this one.
    let other = Identity {
        scope: me.scope.clone(),
        user: "user-b".into(),
    };
    f.wb.note_presence(&other, Err(super::super::gateway::UNREACHABLE.into()));
    assert_eq!(presence(), None);
}

#[test]
fn the_devices_page_says_a_pairing_decision_did_not_reach_the_phone_until_one_goes_out() {
    use crate::session_sync::control::{PairingFailure, pairing_send_change};
    let f = Fixture::new();
    f.backend.controls.store(true, Ordering::SeqCst);
    let me = f.backend.identity.clone();
    let pairing = || f.wb.code_control().expect("settings").pairing;
    let failure = |error: &str, cancelled: bool| PairingFailure {
        identity: me.clone(),
        error: error.into(),
        cancelled,
    };
    assert_eq!(pairing(), None, "nothing sent yet");

    f.wb.note_pairing_send(
        &me,
        Some(failure(
            "session sync: Gateway refused the call (503 unavailable)",
            false,
        )),
    );
    assert_eq!(
        pairing().as_deref(),
        Some("Couldn't send the approval to your phone: Gateway refused the call (503 unavailable). It will retry.")
    );
    f.wb.note_pairing_send(&me, Some(failure(super::super::gateway::UNREACHABLE, false)));
    assert_eq!(
        pairing().as_deref(),
        Some("Couldn't send the approval to your phone: Nexus Gateway can't be reached. It will retry.")
    );
    f.wb.note_pairing_send(&me, Some(failure(crate::computer::TIMED_OUT, true)));
    assert_eq!(
        pairing().as_deref(),
        Some("Couldn't send the cancellation to your phone: Nexus Gateway can't be reached. It will retry.")
    );

    // Another account's pass says nothing about this one.
    let other = Identity {
        scope: me.scope.clone(),
        user: "user-b".into(),
    };
    f.wb.note_pairing_send(&other, None);
    assert!(pairing().is_some());

    // A pass that sends clears it.
    f.wb.note_pairing_send(&me, None);
    assert_eq!(pairing(), None);

    // Logged only on a change: the pass runs every 2 s.
    let refused = failure("pairing relay unavailable", false);
    assert!(pairing_send_change(None, Some(&refused)).is_some_and(|line| line.contains("pairing relay unavailable")));
    assert_eq!(pairing_send_change(Some(&refused), Some(&refused.clone())), None);
    assert!(pairing_send_change(Some(&refused), Some(&failure("other", false))).is_some());
    assert!(pairing_send_change(Some(&refused), None).is_some());
    assert_eq!(pairing_send_change(None, None), None);
}

#[test]
fn the_devices_page_lists_the_devices_that_can_control_this_computer() {
    use crate::session_sync::control::Controller;
    let f = Fixture::new();
    f.backend.controls.store(true, Ordering::SeqCst);
    let me = f.backend.identity.clone();
    *f.backend.controllers.lock().expect("controllers") = vec!["dev_phone".into(), "dev_laptop".into()];
    f.wb.store()
        .control_grant(&me, DeviceTrust::Approvals, "dev_phone")
        .expect("connected here");
    f.wb.set_code_control(false).expect("off");
    let controllers = || f.wb.code_control().expect("settings").controllers;
    let row = |id: &str, connected_here: bool, allowed: bool| Controller {
        device_id: id.into(),
        connected_here,
        allowed,
        last_used: None,
        last_linked: None,
        browser: false,
    };
    // Remote control off: listed, and neither can control this computer.
    assert_eq!(
        controllers(),
        [row("dev_phone", true, false), row("dev_laptop", false, false)]
    );
    // On: only the device the person allowed here. A trusted device alone is not enough.
    f.wb.set_code_control(true).expect("on");
    assert_eq!(
        controllers(),
        [row("dev_phone", true, true), row("dev_laptop", false, false)]
    );
    // Scoped to the phones connected here (`nexus devices serve`): the same.
    f.wb.store()
        .set_granted_control(&me, DeviceTrust::Approvals, true)
        .expect("scoped");
    assert_eq!(
        controllers(),
        [row("dev_phone", true, true), row("dev_laptop", false, false)]
    );
    // This computer isn't trusted now: no command opens.
    *f.backend.hindrance.lock().expect("hindrance") = Some(Hindrance::NotTrusted);
    assert!(controllers().iter().all(|controller| !controller.allowed));
}
