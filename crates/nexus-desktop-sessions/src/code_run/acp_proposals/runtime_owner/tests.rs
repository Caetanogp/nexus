use std::{
    path::Path,
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use nexus_desktop_gateway::{Gateway, account::AccountGateway, backend::ExecutionAuthority};
use nexus_workbench::{Config, acp_profile::LocalProfile, app_actions::acp_setup::Review, local_acp::SessionIdentity};
use tokio::{sync::oneshot, task::JoinHandle, time::timeout};

use super::*;

const GATEWAY: &str = "https://gateway.invalid";
const SCOPE: &str = "https://gateway.invalid|same-organization";
const RENAMED: &str = "https://gateway.invalid|renamed";
const LIMIT: Duration = Duration::from_secs(5);

pub(in crate::code_run) struct Fixture {
    pub(in crate::code_run) dir: tempfile::TempDir,
    pub(in crate::code_run) host: Arc<GpuiHost>,
    pub(in crate::code_run) wb: Workbench,
    authority: Arc<AtomicU64>,
    account: AccountGateway,
    id: ProfileId,
}

impl Fixture {
    fn new_adapter(data: &Path, composer: crate::code_run::mcp_setup::Slot) -> Adapter {
        std::fs::create_dir_all(crate::paths::test_root().join("home")).expect("create the fixture registry home");
        let mut adapter = Adapter::new(data.to_path_buf(), composer);
        adapter.runtime_owner.test_policy = Some(AtomicBool::new(true));
        adapter
    }

    pub(in crate::code_run) async fn new() -> Self {
        Self::with_host(|host| host).await
    }

    pub(in crate::code_run) async fn with_host(
        wrap: impl FnOnce(Arc<GpuiHost>) -> Arc<dyn nexus_workbench::Host>,
    ) -> Self {
        let dir = tempfile::tempdir().expect("create a profile fixture directory");
        let mut host = crate::code_run::fixture_host(Arc::new(|| None));
        let adapter = Self::new_adapter(dir.path(), host.mcp_setup.clone());
        host.acp_proposals = Some(Arc::new(adapter));
        *host.scope.write().expect("set fixture scope") = SCOPE.into();
        let host = Arc::new(host);
        let wb = Workbench::new(
            nexus_workbench::app_store::open(dir.path(), true).expect("open fixture workbench store"),
            wrap(host.clone()),
            Config {
                scope: SCOPE.into(),
                ..Config::default()
            },
        )
        .expect("create fixture workbench");
        let fixture = Self {
            dir,
            host,
            wb,
            authority: Arc::new(AtomicU64::new(0)),
            account: AccountGateway::fixture(Arc::new(Gateway::for_view_test_at(crate::code_run::runtime(), GATEWAY))),
            id: ProfileId::generate(),
        };
        fixture
            .switch("account A")
            .await
            .expect("first account task")
            .expect("activate first account");
        fixture.owner().draining.notified().await;
        let id = fixture.id;
        fixture
            .adapter()
            .use_profiles(
                &tokio::runtime::Handle::current(),
                |_, _| BTreeMap::new(),
                move |_, _, owner, profiles| {
                    profiles.insert(id, owner, profile("A"))?;
                    let review = profiles.review(id, owner)?;
                    profiles.approve(id, owner, review)?;
                    Ok(())
                },
            )
            .await
            .expect("save the first account's approved profile");
        fixture
    }

    pub(in crate::code_run) fn adapter(&self) -> &Arc<Adapter> {
        self.host.acp_proposals.as_ref().expect("fixture has local ACP enabled")
    }

    pub(in crate::code_run) fn disallow_by_policy(&self) {
        self.owner()
            .test_policy
            .as_ref()
            .unwrap()
            .store(false, Ordering::SeqCst);
    }

    fn owner(&self) -> &Owner {
        &self.adapter().runtime_owner
    }

    pub(in crate::code_run) fn switch(&self, person: &str) -> JoinHandle<Result<(), String>> {
        self.bind(SCOPE, person)
    }

    fn binding(&self, scope: &str, person: &str) -> AccountBinding {
        let authority_epoch = self.authority.fetch_add(1, Ordering::SeqCst) + 1;
        AccountBinding {
            scope: scope.into(),
            user: local_acp::person_id(person),
            organization: "stable-organization".into(),
            composer_account: self.account.clone(),
            execution: ExecutionAuthority::from_read(self.authority.clone(), authority_epoch),
            installation: None,
        }
    }

    fn bind(&self, scope: &str, person: &str) -> JoinHandle<Result<(), String>> {
        *self.host.scope.write().expect("change the current scope") = scope.into();
        self.wb.set_scope(scope);
        let adapter = self.adapter();
        let epoch = adapter
            .set_account(Some(self.binding(scope, person)), || {
                self.wb.request_stop_local_acp();
            })
            .expect("replace the account");
        nexus_task::spawn(adapter.clone().transition(self.wb.clone(), epoch))
    }

    fn admitted(&self) -> Admitted {
        let adapter = self.adapter();
        let installation = adapter.checked_installation().expect("installation is available");
        adapter.admission(installation).expect("current account is admitted")
    }

    fn profile_path(&self) -> std::path::PathBuf {
        local_acp::profile_database().expect("resolve fixture registry")
    }

    async fn wait_until_draining(&self) {
        timeout(LIMIT, self.owner().draining.notified())
            .await
            .expect("account transition must reach the drain gate");
        assert!(self.host.local_acp_owner(|_, _| ()).is_err());
    }

    async fn assert_second_account_registry(&self) {
        let id = self.id;
        self.adapter()
            .use_profiles(
                &tokio::runtime::Handle::current(),
                |_, _| BTreeMap::new(),
                move |_, _, owner, profiles| {
                    assert_eq!(owner.user, crate::services::local_acp::person_id("account B"));
                    assert!(profiles.get(id, owner).is_none());
                    profiles.insert(id, owner, profile("B"))?;
                    assert_eq!(profiles.get(id, owner).expect("read B's profile").profile().name(), "B");
                    Ok(())
                },
            )
            .await
            .expect("use account B's own registry");
    }
}

fn profile(name: &str) -> LocalProfile {
    let executable = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../nexus-workbench/tests/fixtures/acp/fresh")
        .canonicalize()
        .expect("locate the offline fixture");
    let profile = Profile::parse(
        &serde_json::json!({
            "version": 1, "name": name, "protocol": "acp", "command": executable,
        })
        .to_string(),
    )
    .expect("parse the test profile");
    LocalProfile::new(profile, BTreeMap::new()).expect("create the test profile")
}

#[tokio::test]
async fn delayed_registry_open_drains_before_the_next_account_and_skips_the_stale_operation() {
    let fixture = Fixture::new().await;
    let runtime = tokio::runtime::Handle::current();
    let (reading, opened) = oneshot::channel();
    let (release, resume) = oneshot::channel();
    let mut reading = Some((reading, resume));
    let mut query = pin!(fixture.adapter().use_profiles(
        &runtime,
        move |_, _| {
            if let Some((reading, resume)) = reading.take() {
                reading.send(()).expect("notify that registry opening has started");
                resume.blocking_recv().expect("release the delayed registry read");
            }
            BTreeMap::new()
        },
        |_, _, _, _| -> Result<(), String> { panic!("withdrawal during open must skip the callback") }
    ));
    assert!(futures::poll!(query.as_mut()).is_pending());
    timeout(LIMIT, opened)
        .await
        .expect("registry open deadline")
        .expect("registry read began");

    let switched = fixture.switch("account B");
    fixture.wait_until_draining().await;
    release.send(()).expect("release registry open");
    timeout(LIMIT, switched)
        .await
        .expect("switch deadline")
        .expect("finish the switch")
        .expect("activate the next account");
    assert_eq!(query.await.expect_err("stale open must be refused"), LOCAL_ONLY);
    fixture.assert_second_account_registry().await;
}

#[tokio::test]
async fn admitted_edit_drains_and_its_delayed_result_cannot_reach_the_next_account() {
    let fixture = Fixture::new().await;
    let runtime = tokio::runtime::Handle::current();
    let wb = fixture.wb.clone();
    let id = fixture.id;
    let (editing, admitted) = oneshot::channel();
    let (release, resume) = oneshot::channel();
    let mut edit = pin!(fixture.adapter().use_profiles(
        &runtime,
        |_, _| BTreeMap::new(),
        move |_, _, owner, profiles| {
            // The normal Workbench entry reacquires the launch guard from within the registry callback.
            wb.custom_acp_history().select(SessionIdentity::Acp(id), profiles)?;
            editing.send(()).expect("notify that the edit is admitted");
            resume.blocking_recv().expect("release the delayed edit");
            profiles.edit(id, owner, profile("A edited"))?;
            Ok("old account result")
        }
    ));
    assert!(futures::poll!(edit.as_mut()).is_pending());
    timeout(LIMIT, admitted)
        .await
        .expect("edit deadline")
        .expect("edit began");

    let switched = fixture.switch("account B");
    fixture.wait_until_draining().await;
    release.send(()).expect("finish the admitted edit before activating B");
    timeout(LIMIT, switched)
        .await
        .expect("switch deadline")
        .expect("finish the switch")
        .expect("activate the next account");
    assert_eq!(edit.await.expect_err("the completed result belongs to A"), LOCAL_ONLY);
    fixture.assert_second_account_registry().await;

    fixture
        .switch("account A")
        .await
        .expect("first account task")
        .expect("return to the first account");
    fixture
        .adapter()
        .use_profiles(
            &runtime,
            |_, _| BTreeMap::new(),
            move |_, _, owner, profiles| {
                assert_eq!(
                    profiles
                        .get(id, owner)
                        .expect("reopen A's edited profile")
                        .profile()
                        .name(),
                    "A edited"
                );
                assert!(
                    profiles.resolve(id, owner).is_none(),
                    "editing the old profile lost its prior approval"
                );
                Ok(())
            },
        )
        .await
        .expect("use the first account's original registry");
}

#[tokio::test]
async fn panicking_callbacks_do_not_skip_the_next_account_drain() {
    let fixture = Fixture::new().await;
    let result: Result<(), String> = fixture
        .adapter()
        .use_profiles(
            &tokio::runtime::Handle::current(),
            |_, _| BTreeMap::new(),
            |_, _, _, _| panic!("synthetic profile callback panic"),
        )
        .await;
    assert!(result.is_err());

    let host = fixture.host.clone();
    let panic = nexus_task::spawn_blocking(move || {
        host.local_acp_owner(|_, _| -> () { panic!("synthetic launch callback panic") })
    })
    .await
    .expect_err("launch callback panicked");
    assert!(panic.is_panic());

    let transition = fixture.switch("account B");
    assert!(fixture.host.local_acp_owner(|_, _| ()).is_err());
    timeout(LIMIT, transition)
        .await
        .expect("drain both gates")
        .expect("B transition task")
        .expect("activate B");
    assert_eq!(
        fixture.host.local_acp_owner(|_, owner| owner.user).expect("admit B"),
        crate::services::local_acp::person_id("account B")
    );
    fixture.assert_second_account_registry().await;
}

#[tokio::test]
async fn local_publication_refuses_during_account_withdrawal() {
    let fixture = Fixture::new().await;
    fixture
        .host
        .local_acp_publication(|scope, publishing_owner| {
            assert_eq!(scope, SCOPE);
            assert_eq!(
                publishing_owner.user,
                crate::services::local_acp::person_id("account A")
            );
        })
        .expect("publish under account A");

    let switch = fixture.switch("account B");
    assert!(
        fixture
            .host
            .local_acp_publication(|_, _| panic!("publication admitted during withdrawal"))
            .is_err()
    );
    timeout(LIMIT, switch)
        .await
        .expect("drain account A")
        .expect("B transition task")
        .expect("activate account B");
    fixture
        .host
        .local_acp_publication(|_, publishing_owner| {
            assert_eq!(
                publishing_owner.user,
                crate::services::local_acp::person_id("account B")
            );
        })
        .expect("publish under account B");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stale_rename_cannot_move_the_previous_accounts_registry() {
    let fixture = Fixture::new().await;
    let old = fixture.admitted();
    let transition = fixture.owner().drain.lock().await;
    let delayed = fixture.bind(RENAMED, "account A");
    let next = fixture.switch("account B");
    drop(transition);
    assert!(
        timeout(LIMIT, delayed)
            .await
            .expect("rename task deadline")
            .expect("rename task")
            .is_err()
    );
    timeout(LIMIT, next)
        .await
        .expect("next account deadline")
        .expect("account task")
        .expect("activate B");
    fixture.assert_second_account_registry().await;
    let db = fixture.profile_path();
    let mut source = Profiles::open(&db, SCOPE, old.owner, |_, _| BTreeMap::new()).expect("open original registry");
    let mut destination =
        Profiles::open(&db, RENAMED, old.owner, |_, _| BTreeMap::new()).expect("open destination registry");
    assert!(source.resolve(fixture.id, old.owner).is_some());
    assert!(destination.resolve(fixture.id, old.owner).is_none());
}

#[tokio::test]
async fn verified_organization_keeps_its_approval_after_the_handle_changes() {
    let fixture = Fixture::new().await;
    let previous = fixture.admitted();
    let db = fixture.profile_path();
    let mut old = Profiles::open(&db, SCOPE, previous.owner, |_, _| BTreeMap::new()).expect("open old profile");
    let revision = old
        .resolve(fixture.id, previous.owner)
        .expect("original approval")
        .revision();
    fixture
        .bind(RENAMED, "account A")
        .await
        .expect("finish the rename task")
        .expect("activate the verified rename");
    let current = fixture.admitted();
    assert_eq!(current.owner.user, previous.owner.user);
    assert_eq!(current.owner.installation, previous.owner.installation);
    let mut new = Profiles::open(&db, RENAMED, current.owner, |_, _| BTreeMap::new()).expect("open new profile");
    assert_eq!(
        new.resolve(fixture.id, current.owner)
            .expect("moved approval")
            .revision(),
        revision
    );
    assert!(old.resolve(fixture.id, current.owner).is_none());
}

#[tokio::test]
async fn managed_policy_blocks_an_owner_prepared_under_unmanaged_policy() {
    let fixture = Fixture::new().await;
    let policy = fixture.owner().test_policy.as_ref().expect("fixture policy");
    policy.store(false, Ordering::SeqCst);
    let error = fixture
        .host
        .local_acp_owner(|_, _| panic!("admitted after policy changed"))
        .expect_err("managed policy closes launch admission");
    assert_eq!(error, LOCAL_ONLY);
}

#[tokio::test]
async fn shutdown_refuses_a_queued_account_activation() {
    let fixture = Fixture::new().await;
    let transition = fixture.owner().drain.lock().await;
    let queued = fixture.switch("account B");
    fixture.adapter().close(&fixture.wb, false);
    drop(transition);

    assert!(queued.await.expect("finish the queued transition").is_err());
    assert!(fixture.host.local_acp_owner(|_, _| ()).is_err());
    let changed = fixture
        .adapter()
        .set_account(Some(fixture.binding(SCOPE, "account B")), || {
            panic!("accepted a binding after shutdown")
        });
    assert!(changed.is_none());
}

#[tokio::test]
async fn a_refreshed_binding_keeps_the_proposal_and_runtime_owner() {
    let fixture = Fixture::new().await;
    let adapter = fixture.adapter();
    let (_surface, _receiver) = adapter.mount().expect("mount the review surface");
    let review = adapter.authority().expect("review uses the prepared installation");
    let runtime = fixture.admitted();
    assert_eq!(review.epoch, runtime.epoch);
    assert!(
        review.local_scope == runtime.owner,
        "review and runtime must share the local scope"
    );

    let refreshed = AccountBinding {
        scope: SCOPE.into(),
        user: local_acp::person_id("account A"),
        organization: "stable-organization".into(),
        composer_account: fixture.account.clone(),
        execution: ExecutionAuthority::from_read(fixture.authority.clone(), fixture.authority.load(Ordering::SeqCst)),
        installation: None,
    };
    let scheduled = adapter.set_account(Some(refreshed), || panic!("refreshed sign-in withdrew the owner"));
    assert!(scheduled.is_none());
    assert_eq!(fixture.admitted().epoch, runtime.epoch);
    assert_eq!(adapter.authority().expect("review stays ready").epoch, review.epoch);
}

#[tokio::test]
async fn poisoned_publication_does_not_skip_the_stop_request_on_withdrawal() {
    let fixture = Fixture::new().await;
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        fixture
            .host
            .local_acp_publication(|_, _| panic!("publication callback failed"))
    }));
    assert!(failure.is_err());

    let mut stopped = false;
    let epoch = fixture.adapter().set_account(None, || {
        fixture.wb.request_stop_local_acp();
        stopped = true;
    });
    assert!(epoch.is_some() && stopped);
    assert!(fixture.host.local_acp_owner(|_, _| ()).is_err());
    timeout(LIMIT, fixture.switch("account B"))
        .await
        .expect("account B transition deadline")
        .expect("complete the transition task")
        .expect("activate account B");
    assert_eq!(
        fixture
            .host
            .local_acp_owner(|_, owner| owner.user)
            .expect("admit account B"),
        local_acp::person_id("account B")
    );
}

mod runner;
