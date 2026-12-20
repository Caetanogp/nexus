use nexus_desktop_gateway::{Account, backend::AccountCredential};

use super::*;
use crate::code_run::{runtime, test_loops};

struct RunnerFixture {
    dir: tempfile::TempDir,
    runner: CodeRunner,
    gateway: Arc<Gateway>,
    account: Account,
}

impl RunnerFixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("runner data directory");
        let data = dir.path().to_path_buf();
        let (runner, _) =
            CodeRunner::start_in_with_acp(data.clone(), GATEWAY, SCOPE, test_loops(&data), |data, _, composer| {
                Some(Arc::new(Fixture::new_adapter(data, composer)))
            })
            .expect("open the runner")
            .expect("take the workbench store");
        let (gateway, _) = Gateway::for_authenticated_view_test_at(runtime(), GATEWAY, "fake-initial");
        let account = Account::from_json(&serde_json::json!({
            "tenant": { "slug": "same-organization", "id": "stable-organization", "kind": "personal" },
            "user": { "id": "test-person" }
        }))
        .expect("personal account");
        Self {
            dir,
            runner,
            gateway: Arc::new(gateway),
            account,
        }
    }

    fn adapter(&self) -> &Arc<Adapter> {
        self.runner.host.acp_proposals.as_ref().expect("fixture adapter")
    }

    fn credential(&self) -> (ExecutionAuthority, AccountGateway) {
        let Some(AccountCredential::SignedIn(execution)) = self.gateway.account_credential() else {
            panic!("fixture must have a signed-in credential");
        };
        let account =
            AccountGateway::for_credential(self.gateway.clone(), AccountCredential::SignedIn(execution.clone()))
                .expect("credential belongs to fixture Gateway");
        (execution, account)
    }

    async fn bind(&self) {
        self.runner
            .set_acp_proposal_account(&self.account, GATEWAY, Some(self.credential()));
        timeout(LIMIT, self.adapter().runtime_owner.activated.notified())
            .await
            .expect("admit the account");
    }

    fn assert_unbound(&self) {
        assert!(self.adapter().control.lock().expect("read binding").account.is_none());
        assert!(self.runner.host.local_acp_owner(|_, _| ()).is_err());
    }
}

#[tokio::test]
async fn runner_refuses_team_accounts_and_a_mismatched_gateway() {
    let fixture = RunnerFixture::new();
    let team = Account {
        personal: false,
        ..fixture.account.clone()
    };
    fixture
        .runner
        .set_acp_proposal_account(&team, GATEWAY, Some(fixture.credential()));
    fixture.assert_unbound();
    fixture.runner.set_acp_proposal_account(
        &fixture.account,
        "https://other-gateway.invalid",
        Some(fixture.credential()),
    );
    fixture.assert_unbound();
    fixture.bind().await;
}

#[tokio::test]
async fn a_token_change_withdraws_the_old_owner_and_starts_the_drain() {
    let fixture = RunnerFixture::new();
    fixture.bind().await;
    let adapter = fixture.adapter();
    let old = adapter.control.lock().expect("read the original owner").epoch;
    timeout(LIMIT, adapter.runtime_owner.draining.notified())
        .await
        .expect("the original activation drained");
    fixture.gateway.test_set_token(Some("fake-renewed".into()));
    assert!(fixture.runner.host.local_acp_owner(|_, _| ()).is_err());

    fixture.bind().await;
    timeout(LIMIT, adapter.runtime_owner.draining.notified())
        .await
        .expect("binding the renewed credential starts a new drain");
    fixture
        .runner
        .host
        .local_acp_owner(|_, _| ())
        .expect("admit the renewed credential");
    assert_ne!(adapter.control.lock().expect("read the replacement owner").epoch, old);
}

#[tokio::test]
async fn changing_a_poisoned_scope_withdraws_the_previous_account() {
    let fixture = RunnerFixture::new();
    fixture.bind().await;
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = fixture.runner.host.scope.write().expect("hold the old scope");
        panic!("scope update panicked");
    }));
    assert!(failure.is_err());

    fixture.runner.apply_scope(RENAMED);
    fixture.assert_unbound();
    assert_eq!(fixture.runner.host.scope(), RENAMED);
}

mod process;
