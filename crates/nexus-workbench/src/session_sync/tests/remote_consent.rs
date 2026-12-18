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

    // Turning Remote control off takes the yes back, here and in Gateway.
    f.wb.set_code_control(false).expect("off");
    assert!(!f.wb.serves_sessions(backend.as_ref()));
    assert_eq!(f.wb.code_control().expect("settings").consent, Some(false));
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        *f.backend.consents.lock().expect("consents"),
        [false, true, false],
        "Gateway hears each answer: the no, the yes, and the yes taken back"
    );
}

#[tokio::test]
async fn signing_out_withdraws_the_yes_and_the_next_sign_in_asks_again() {
    let f = Fixture::new();
    f.backend.controls.store(true, Ordering::SeqCst);
    f.backend.gateway_trust.store(true, Ordering::SeqCst);
    let backend = f.backend.clone() as Arc<dyn Backend>;
    f.wb.answer_remote_control(true, Some(crate::now_ms())).expect("yes");
    // Gateway hears the yes in the background.
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    f.wb.sign_out_remote_control().await;
    assert_eq!(
        *f.backend.consents.lock().expect("consents"),
        [true, false],
        "Gateway forgets the yes before the token goes"
    );
    assert_eq!(f.wb.code_control().expect("settings").consent, None, "asked again");
    assert!(!f.wb.serves_sessions(backend.as_ref()));
}

#[tokio::test]
async fn an_end_to_end_organization_is_not_asked_and_does_not_serve() {
    let f = Fixture::new();
    f.backend.controls.store(true, Ordering::SeqCst);
    f.backend.gateway_trust.store(true, Ordering::SeqCst);
    let backend = f.backend.clone() as Arc<dyn Backend>;
    let asks = |f: &Fixture| crate::device_link::consent::asks(&f.wb.code_control().expect("settings"));
    assert!(!asks(&f), "not before Gateway said");
    let identity = f.backend.identity.clone();
    f.wb.set_end_to_end_org(&identity, false);
    assert!(asks(&f));
    f.wb.answer_remote_control(true, Some(crate::now_ms())).expect("yes");
    assert!(f.wb.serves_sessions(backend.as_ref()));
    f.wb.set_end_to_end_org(&identity, true);
    assert!(!f.wb.serves_sessions(backend.as_ref()), "sealed even after a yes");
    f.wb.set_code_control(false).expect("off");
    assert!(!asks(&f), "never asked in an end-to-end organization");
}

/// A CLI's or a server's answer: kept in its own store, and Gateway hears it before the call returns.
#[tokio::test]
async fn a_process_without_the_app_keeps_the_answer_and_tells_gateway_before_it_returns() {
    use crate::device_link::consent::{FRESH_SIGN_IN_MS, SIGN_IN_AGAIN};
    use crate::device_link::consent_answer::{Answerer, Standing};
    let backend = FakeBackend::new("user_cli");
    let store = Store::in_memory().expect("store");
    let answerer = Answerer::new(&store, backend.as_ref());
    let identity = backend.identity.clone();

    assert!(
        answerer.standing().await.is_err(),
        "nobody is asked before Gateway said"
    );
    *backend.end_to_end.lock().expect("e2e") = Some(false);
    assert_eq!(answerer.standing().await, Ok(Standing::Unanswered));

    let now = crate::now_ms();
    let stale = answerer.answer(true, Some(now - FRESH_SIGN_IN_MS - 1)).await;
    assert_eq!(stale.err().as_deref(), Some(SIGN_IN_AGAIN));
    assert_eq!(answerer.kept(), Ok(None), "a refused yes keeps nothing");

    answerer.answer(true, Some(now - 1000)).await.expect("yes");
    assert_eq!(answerer.standing().await, Ok(Standing::Answered(true)));
    assert!(
        store.control_enabled(&identity).expect("switch"),
        "a yes turns Remote control on"
    );
    *backend.end_to_end.lock().expect("e2e") = None;
    assert_eq!(
        answerer.standing().await,
        Ok(Standing::Answered(true)),
        "Gateway down: the answer here stands"
    );

    assert_eq!(answerer.withdraw().await, Ok(true));
    assert_eq!(answerer.withdraw().await, Ok(false), "nothing left to take back");
    assert_eq!(answerer.kept(), Ok(Some(false)));
    answerer.answer(true, Some(now)).await.expect("yes again");
    answerer.sign_out().await.expect("signed out");
    assert_eq!(answerer.kept(), Ok(None), "the next sign-in asks again");
    assert_eq!(
        *backend.consents.lock().expect("consents"),
        [true, false, true, false],
        "Gateway hears each yes and each withdrawal"
    );

    *backend.end_to_end.lock().expect("e2e") = Some(true);
    answerer.answer(true, Some(now)).await.expect("yes");
    assert_eq!(
        answerer.standing().await,
        Ok(Standing::EndToEnd),
        "an end-to-end organization wins"
    );
}

#[test]
fn nexus_devices_serve_follows_the_answer_the_cli_keeps() {
    use crate::device_link::consent_answer::follow;
    let identity = FakeBackend::new("user_cli").identity.clone();
    let (log, served) = (Store::in_memory().expect("log"), Store::in_memory().expect("served"));
    log.set_remote_control_consent(&identity, true, 1).expect("yes");
    follow(&log, &served, &identity).expect("follow");
    assert_eq!(served.remote_control_consent(&identity), Ok(Some(true)));
    log.forget_remote_control_consent(&identity).expect("signed out");
    follow(&log, &served, &identity).expect("follow");
    assert_eq!(served.remote_control_consent(&identity), Ok(None));
}

#[tokio::test]
async fn another_accounts_end_to_end_answer_does_not_hold_this_one_back() {
    let f = Fixture::new();
    f.backend.controls.store(true, Ordering::SeqCst);
    f.backend.gateway_trust.store(true, Ordering::SeqCst);
    let backend = f.backend.clone() as Arc<dyn Backend>;
    let identity = f.backend.identity.clone();
    f.wb.set_end_to_end_org(&identity, false);
    f.wb.answer_remote_control(true, Some(crate::now_ms())).expect("yes");

    // The account signed in before a switch: its end-to-end organization and refused socket are its own.
    let before = Identity {
        user: format!("{}-before", identity.user),
        ..identity.clone()
    };
    f.wb.set_end_to_end_org(&before, true);
    let refused = crate::device_link::serve::tagged(&before, "refused:end_to_end_org");
    f.wb.store()
        .set_link_setting(crate::device_link::serve::STATE_KEY, &refused)
        .expect("refused");
    assert_eq!(f.wb.end_to_end_org(&identity), None, "Gateway is asked again");
    assert!(f.wb.serves_sessions(backend.as_ref()));
}
