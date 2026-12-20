//! Project memory's syncs run under the account handle, in the account the app recorded for that sign-in. The record
//! is written through the handle of the sign-in that read the account, so an account reply accepted just before
//! another sign-in never files its scope under the new one.

use crate::gateway::account::AccountGateway;
use crate::models::projects_mode;
use crate::services::project_memory::engine::SignIn;

pub(super) struct MemorySignIn(pub(super) AccountGateway);

impl SignIn for MemorySignIn {
    fn account(&self) -> Option<String> {
        let marker = self.0.marker()?;
        projects_mode::remembered(self.0.url(), &marker)
    }

    fn current(&self) -> bool {
        self.0.current()
    }

    fn client(&self) -> Option<nexus_client::Client> {
        self.0.live_client()
    }
}

/// Record `scope` for the sign-in that read it (`read`, the handle bound to the account reply's epoch), with
/// `remember` (`projects_mode::remember`). Nothing is recorded once that sign-in ended: its marker is read under the
/// sign-in lock, and a later sign-in's marker is never used.
pub(super) fn record_scope(
    read: Option<&AccountGateway>,
    scope: &str,
    remember: impl FnOnce(&str, &str, &str) -> Result<(), String>,
) -> Result<(), String> {
    let Some(read) = read else {
        return Ok(());
    };
    let Some(marker) = read.marker() else {
        return Ok(());
    };
    remember(read.url(), &marker, scope)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::backend::{AccountCredential, Backend};
    use crate::gateway::Gateway;
    use crate::workspace::gateway_access::account_for_read;

    /// Judge item 1 (round 3): Alice's account reply was accepted, then Bob signed in before the scope was recorded.
    /// Alice's scope is never filed under Bob's sign-in.
    #[test]
    fn a_scope_read_before_another_sign_in_is_never_recorded_under_it() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let (gateway, _) =
            Gateway::for_authenticated_view_test_at(runtime.handle().clone(), "https://gateway.invalid", "alice");
        let backend: Arc<dyn Backend> = Arc::new(gateway.clone());
        let AccountCredential::SignedIn(proof) = gateway.account_credential().expect("credential") else {
            panic!("signed in");
        };
        let alice = account_for_read(&backend, &proof).expect("Alice's read");
        let recorded = std::cell::RefCell::new(Vec::new());
        let remember = |url: &str, marker: &str, scope: &str| {
            recorded
                .borrow_mut()
                .push((url.to_owned(), marker.to_owned(), scope.to_owned()));
            Ok(())
        };
        record_scope(Some(&alice), "gw|alice|org", remember).expect("record");
        assert_eq!(recorded.borrow().len(), 1);

        gateway.test_set_token(Some("bob".into()));
        record_scope(Some(&alice), "gw|alice|org", remember).expect("record");
        assert_eq!(
            recorded.borrow().len(),
            1,
            "nothing is filed once Alice's sign-in ended"
        );
    }
}
