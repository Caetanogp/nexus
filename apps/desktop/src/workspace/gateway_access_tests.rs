//! The account context against a real `Gateway`: a held context stops once its credential is replaced, and a chosen
//! Gateway keeps its signed-out state across windows.

use std::sync::Arc;

use crate::gateway::{Event, Gateway, Verb};

#[test]
fn a_held_account_context_cannot_dispatch_after_replacing_its_credential() {
    use super::AccountGateway;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("count Gateway requests");
    listener.set_nonblocking(true).expect("set nonblocking");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let (gateway, _) = Gateway::test_at(
        runtime.handle().clone(),
        &format!("http://{}", listener.local_addr().unwrap()),
    );
    assert!(gateway.account_credential().is_none());
    gateway.test_set_token(Some("first-fixture-token".into()));
    let held = AccountGateway::fixture(Arc::new(gateway.clone()));
    assert!(held.current());

    gateway.test_set_token(None);
    assert!(gateway.account_credential().is_none());
    gateway.test_set_token(Some("first-fixture-token".into()));
    assert!(
        !held.current(),
        "returning to the same token does not revive the handle"
    );
    let answer = runtime.block_on(held.request(Verb::Post, "/v1/diagnostics/feedback".into(), None));
    assert_eq!(answer.unwrap_err(), "The signed-in account changed.");
    assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
}

#[test]
fn a_gateway_chosen_while_local_stays_signed_out_in_a_later_window() {
    use super::GatewayAccess;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let (first, _) = Gateway::test_at(runtime.handle().clone(), "http://127.0.0.1:9");
    let (gateway, _) = GatewayAccess::new(Arc::new(first)).choose_gateway("http://127.0.0.1:10", false);
    assert_eq!(gateway.saved_sign_in(), Some(false));
    let (later, mut events) = gateway.window();
    assert_eq!(later.saved_sign_in(), Some(false));
    later.restore();
    assert!(matches!(events.try_recv(), Ok(Event::SignedOut)));
    assert!(later.marker().is_none());

    let (second, _) = Gateway::test_at(runtime.handle().clone(), "http://127.0.0.1:11");
    second.resolve_signed_out();
    second.test_preload_with(std::time::Duration::ZERO, || panic!("must not read the keychain"));
    second.test_restore_with(|| panic!("must not read the keychain"));
    assert_eq!(second.saved_sign_in(), Some(false));
    second.test_set_token(Some("explicit-sign-in-fixture".into()));
    assert_eq!(second.saved_sign_in(), Some(true));
}
