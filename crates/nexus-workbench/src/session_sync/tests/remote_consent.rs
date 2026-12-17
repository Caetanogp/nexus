//! "Enable Remote control on this computer?": only the person's answer here sets it.
use super::*;

#[tokio::test]
async fn only_the_persons_answer_here_sets_the_consent() {
    let f = Fixture::new();
    f.backend.controls.store(true, Ordering::SeqCst);
    f.backend.gateway_trust.store(true, Ordering::SeqCst);
    let identity = f.backend.identity.clone();
    let backend = f.backend.clone() as Arc<dyn Backend>;
    assert_eq!(f.wb.code_control().expect("settings").consent, None, "not asked yet");

    // Remote control turned on by the switch, by a pairing's grant, and a mailbox pass that read Gateway: no answer.
    f.wb.set_code_control(true).expect("on");
    crate::session_sync::control_loop::set_granted_control(&f.wb.store(), &identity, DeviceTrust::Gateway, true)
        .expect("grant");
    f.wb.control_sessions_once().await;
    assert_eq!(f.wb.code_control().expect("settings").consent, None);
    assert!(!f.wb.serves_sessions(backend.as_ref()), "no serve socket without a yes");

    // A yes with a stale sign-in is refused and keeps nothing.
    let now = crate::now_ms();
    let stale = Some(now - crate::device_link::consent::FRESH_SIGN_IN_MS - 1);
    let refused = f.wb.answer_remote_control(true, stale);
    assert_eq!(
        refused.err().as_deref(),
        Some(crate::device_link::consent::SIGN_IN_AGAIN)
    );
    assert_eq!(f.wb.code_control().expect("settings").consent, None);

    // A no keeps the switch as it is; a yes after a fresh sign-in turns Remote control on.
    f.wb.set_code_control(false).expect("off");
    let no = f.wb.answer_remote_control(false, None).expect("no");
    assert_eq!((no.consent, no.enabled), (Some(false), false));
    let yes = f.wb.answer_remote_control(true, Some(now - 1000)).expect("yes");
    assert_eq!((yes.consent, yes.enabled), (Some(true), true));
    assert!(f.wb.serves_sessions(backend.as_ref()));

    // The switch still turns control off, and keeps the answer.
    f.wb.set_code_control(false).expect("off");
    assert!(!f.wb.serves_sessions(backend.as_ref()));
    assert_eq!(f.wb.code_control().expect("settings").consent, Some(true));
}
