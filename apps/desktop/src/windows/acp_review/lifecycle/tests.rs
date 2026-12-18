use super::*;
use crate::backend::{AccountCredential, Backend};
use crate::gateway::{Account, Gateway};
use std::sync::Arc;

fn account() -> Account {
    Account::from_json(&serde_json::json!({"tenant": {"id": "org"}})).unwrap()
}

fn identity(credential: &str) -> Identity {
    Identity::at("https://gateway.invalid", credential.into(), &account()).unwrap()
}

fn owner(identity: &Identity, current: bool) -> Option<Owner<'_>> {
    Some(Owner {
        identity,
        scope: "gateway|org",
        current,
    })
}

#[test]
fn accepted_reads_share_a_host_until_the_owner_or_runner_changes() {
    let first = identity("first");
    let other = identity("other");
    let read = |identity, scope, same_runner| {
        Event::AccountRead(Some(AccountRead {
            identity,
            scope,
            same_runner,
        }))
    };

    assert_eq!(transition(None, Event::AccountRead(None)), Change::Keep);
    assert_eq!(transition(owner(&first, true), Event::AccountRead(None)), Change::Keep);
    assert_eq!(transition(None, read(&first, "gateway|org", true)), Change::Replace);
    assert_eq!(
        transition(owner(&first, true), read(&first, "gateway|org", true)),
        Change::Keep
    );
    assert_eq!(
        transition(owner(&first, true), read(&first, "gateway|org", false)),
        Change::Replace
    );
    assert_eq!(
        transition(owner(&first, false), read(&first, "gateway|org", true)),
        Change::Replace
    );
    assert_eq!(
        transition(owner(&first, true), read(&first, "gateway|other", true)),
        Change::Replace
    );
    assert_eq!(
        transition(owner(&first, true), read(&other, "gateway|org", true)),
        Change::Replace
    );
}

#[test]
fn credential_replacement_withdraws_before_an_account_reply() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (gateway, _) =
        Gateway::for_authenticated_view_test_at(runtime.handle().clone(), "https://gateway.invalid", "first-token");
    let backend: Arc<dyn Backend> = Arc::new(gateway.clone());
    let AccountCredential::SignedIn(proof) = gateway.account_credential().unwrap() else {
        panic!("signed in")
    };
    let accepted = super::super::account_for_read(&backend, &proof).unwrap();
    let identity = Identity::current(&gateway, &account()).unwrap();

    gateway.test_set_token(Some("first-token".into()));
    assert_eq!(
        transition(owner(&identity, accepted.current()), Event::CredentialsChanged),
        Change::Keep
    );

    gateway.test_set_token(Some("second-token".into()));
    assert_eq!(
        transition(owner(&identity, accepted.current()), Event::CredentialsChanged),
        Change::Withdraw
    );
    assert!(super::super::select_account(&backend, gateway.url(), true, false, &proof).is_none());
}

#[test]
fn account_and_runner_scope_changes_withdraw_the_previous_owner() {
    let first = identity("first");
    let other = identity("other");
    assert_eq!(
        transition(owner(&first, true), Event::IdentityChanged(Some(&first))),
        Change::Keep
    );
    assert_eq!(
        transition(owner(&first, false), Event::IdentityChanged(Some(&first))),
        Change::Withdraw
    );
    assert_eq!(
        transition(owner(&first, true), Event::IdentityChanged(Some(&other))),
        Change::Withdraw
    );
    assert_eq!(
        transition(owner(&first, true), Event::IdentityChanged(None)),
        Change::Withdraw
    );
    assert_eq!(
        transition(owner(&first, true), Event::ScopeChanged("gateway|org")),
        Change::Keep
    );
    assert_eq!(
        transition(owner(&first, true), Event::ScopeChanged("gateway|other")),
        Change::Withdraw
    );
}

#[test]
fn closing_the_last_main_window_or_tearing_down_withdraws() {
    let first = identity("first");
    assert_eq!(
        transition(
            owner(&first, true),
            Event::WindowClosed {
                main_windows_left: true
            }
        ),
        Change::Keep
    );
    assert_eq!(
        transition(
            owner(&first, true),
            Event::WindowClosed {
                main_windows_left: false
            }
        ),
        Change::Withdraw
    );
    assert_eq!(transition(owner(&first, true), Event::Teardown), Change::Withdraw);
    assert_eq!(transition(None, Event::Teardown), Change::Keep);
}

#[test]
fn a_read_without_a_matching_open_main_window_cannot_select_an_account() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (gateway, _) =
        Gateway::for_authenticated_view_test_at(runtime.handle().clone(), "https://gateway.invalid", "fixture-token");
    let (side, _) = gateway.window();
    let AccountCredential::SignedIn(proof) = side.account_credential().unwrap() else {
        panic!("signed in")
    };
    let backend: Arc<dyn Backend> = Arc::new(gateway);
    let select = |url, main_open, quitting| super::super::select_account(&backend, url, main_open, quitting, &proof);

    assert!(select(backend.url(), true, false).is_some());
    assert!(select(backend.url(), false, false).is_none());
    assert!(select(backend.url(), true, true).is_none());
    assert!(select("https://other.invalid", true, false).is_none());
}
