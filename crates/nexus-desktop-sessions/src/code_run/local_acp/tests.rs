use std::{
    path::Path,
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use nexus_workbench::{Config, acp_profile::LocalProfile, local_acp::SessionIdentity};
use tokio::{sync::oneshot, task::JoinHandle, time::timeout};

use super::*;

const SCOPE: &str = "offline|same-organization";
const LIMIT: Duration = Duration::from_secs(5);

struct Fixture {
    _dir: tempfile::TempDir,
    host: Arc<GpuiHost>,
    wb: Workbench,
    authority: Arc<AtomicU64>,
    id: ProfileId,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("create a profile fixture directory");
        let mut host = super::super::fixture_host(Arc::new(|| None));
        host.local_acp = Some(Owner::new(dir.path().join("profiles")));
        *host.scope.write().expect("set fixture scope") = SCOPE.into();
        let host = Arc::new(host);
        let wb = Workbench::new(
            nexus_workbench::app_store::open(dir.path(), true).expect("open fixture workbench store"),
            host.clone(),
            Config {
                scope: SCOPE.into(),
                ..Config::default()
            },
        )
        .expect("create fixture workbench");
        let fixture = Self {
            _dir: dir,
            host,
            wb,
            authority: Arc::new(AtomicU64::new(0)),
            id: ProfileId::generate(),
        };
        fixture
            .switch("account A")
            .await
            .expect("first account task")
            .expect("activate first account");
        let id = fixture.id;
        fixture
            .host
            .use_local_acp_profiles(
                &tokio::runtime::Handle::current(),
                |_, _| BTreeMap::new(),
                move |owner, profiles| {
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

    fn owner(&self) -> &Owner {
        self.host.local_acp.as_ref().expect("fixture has local ACP enabled")
    }

    fn switch(&self, person: &str) -> JoinHandle<Result<(), String>> {
        let epoch = self.owner().withdraw(&self.wb);
        let authority_epoch = self.authority.fetch_add(1, Ordering::SeqCst) + 1;
        let candidate = Candidate {
            scope: SCOPE.into(),
            person: person.into(),
            organization: "stable-organization".into(),
            authority: ExecutionAuthority::from_read(self.authority.clone(), authority_epoch),
        };
        tokio::spawn(
            self.host
                .clone()
                .transition_local_acp(self.wb.clone(), epoch, Some(candidate)),
        )
    }

    async fn wait_until_draining(&self) {
        timeout(LIMIT, async {
            while self.owner().drain.try_lock().is_ok() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("account transition must reach the drain gate");
        assert!(self.host.local_acp_owner(|_, _, _| ()).is_err());
    }

    async fn assert_second_account_registry(&self) {
        let id = self.id;
        self.host
            .use_local_acp_profiles(
                &tokio::runtime::Handle::current(),
                |_, _| BTreeMap::new(),
                move |owner, profiles| {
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
    let mut query = pin!(fixture.host.use_local_acp_profiles(
        &runtime,
        move |_, _| {
            if let Some((reading, resume)) = reading.take() {
                reading.send(()).expect("notify that registry opening has started");
                resume.blocking_recv().expect("release the delayed registry read");
            }
            BTreeMap::new()
        },
        |_, _| -> Result<(), String> { panic!("withdrawal during open must skip the callback") }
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
    let mut edit = pin!(fixture.host.use_local_acp_profiles(
        &runtime,
        |_, _| BTreeMap::new(),
        move |owner, profiles| {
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
        .host
        .use_local_acp_profiles(
            &runtime,
            |_, _| BTreeMap::new(),
            move |owner, profiles| {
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
        .host
        .use_local_acp_profiles(
            &tokio::runtime::Handle::current(),
            |_, _| BTreeMap::new(),
            |_, _| panic!("synthetic profile callback panic"),
        )
        .await;
    assert!(result.is_err());
    assert!(fixture.owner().profile_work.is_poisoned());

    let host = fixture.host.clone();
    let panic = tokio::task::spawn_blocking(move || {
        host.local_acp_owner(|_, _, _| -> () { panic!("synthetic launch callback panic") })
    })
    .await
    .expect_err("launch callback panicked");
    assert!(panic.is_panic());
    assert!(fixture.owner().in_flight.is_poisoned());

    let transition = fixture.switch("account B");
    assert!(fixture.host.local_acp_owner(|_, _, _| ()).is_err());
    timeout(LIMIT, transition)
        .await
        .expect("drain both gates")
        .expect("B transition task")
        .expect("activate B");
    assert_eq!(
        fixture.host.local_acp_owner(|_, owner, _| owner.user).expect("admit B"),
        crate::services::local_acp::person_id("account B")
    );
    fixture.assert_second_account_registry().await;
}

#[tokio::test]
async fn local_publication_keeps_the_validated_account_until_the_callback_returns() {
    let fixture = Fixture::new().await;
    let owner = fixture.owner();
    fixture
        .host
        .local_acp_publication(|scope, publishing_owner, _| {
            assert_eq!(scope, SCOPE);
            assert_eq!(
                publishing_owner.user,
                crate::services::local_acp::person_id("account A")
            );
            assert!(matches!(
                owner.active.try_lock(),
                Err(std::sync::TryLockError::WouldBlock)
            ));
        })
        .expect("publish under account A");

    let switch = fixture.switch("account B");
    assert!(
        fixture
            .host
            .local_acp_publication(|_, _, _| panic!("publication admitted during withdrawal"))
            .is_err()
    );
    timeout(LIMIT, switch)
        .await
        .expect("drain account A")
        .expect("B transition task")
        .expect("activate account B");
    fixture
        .host
        .local_acp_publication(|_, publishing_owner, _| {
            assert_eq!(
                publishing_owner.user,
                crate::services::local_acp::person_id("account B")
            );
        })
        .expect("publish under account B");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stale_rename_cannot_move_the_previous_accounts_registry() {
    const RENAMED: &str = "offline|renamed";
    let fixture = Fixture::new().await;
    let old = fixture.host.local_acp_admission().expect("first owner").1;
    let transition = fixture.owner().drain.lock().await;
    let epoch = fixture.owner().withdraw(&fixture.wb);
    *fixture.host.scope.write().expect("change the handle") = RENAMED.into();
    fixture.wb.set_scope(RENAMED);
    let delayed = tokio::spawn(fixture.host.clone().transition_local_acp(
        fixture.wb.clone(),
        epoch,
        Some(Candidate {
            scope: RENAMED.into(),
            ..old.account
        }),
    ));
    *fixture.host.scope.write().expect("return to original scope") = SCOPE.into();
    fixture.wb.set_scope(SCOPE);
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
    let db = fixture.owner().dir.join("profiles.sqlite3");
    let mut source = Profiles::open(&db, SCOPE, old.owner, |_, _| BTreeMap::new()).expect("open original registry");
    let mut destination =
        Profiles::open(&db, RENAMED, old.owner, |_, _| BTreeMap::new()).expect("open destination registry");
    assert!(source.resolve(fixture.id, old.owner).is_some());
    assert!(destination.resolve(fixture.id, old.owner).is_none());
}

#[tokio::test]
async fn verified_organization_keeps_its_approval_after_the_handle_changes() {
    const RENAMED: &str = "offline|renamed";
    let fixture = Fixture::new().await;
    let previous = fixture.host.local_acp_admission().expect("old handle").1;
    let db = fixture.owner().dir.join("profiles.sqlite3");
    let mut old = Profiles::open(&db, SCOPE, previous.owner, |_, _| BTreeMap::new()).expect("open old profile");
    let revision = old
        .resolve(fixture.id, previous.owner)
        .expect("original approval")
        .revision();
    let epoch = fixture.owner().withdraw(&fixture.wb);
    *fixture.host.scope.write().expect("change handle") = RENAMED.into();
    fixture.wb.set_scope(RENAMED);
    fixture
        .host
        .clone()
        .transition_local_acp(
            fixture.wb.clone(),
            epoch,
            Some(Candidate {
                scope: RENAMED.into(),
                ..previous.account
            }),
        )
        .await
        .expect("activate the verified rename");
    let current = fixture.host.local_acp_admission().expect("new handle").1;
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
