use super::*;

const ORG: &str = "stable-org";
const INTERMEDIATE: &str = "offline|renamed-once";
const CURRENT: &str = "offline|current";

struct RecoveryFixture {
    fixture: Fixture,
    db: PathBuf,
    revision: Uuid,
}

impl RecoveryFixture {
    fn new() -> Self {
        let fixture = Fixture::new();
        let db = fixture.dir.path().join("approvals.db");
        fixture
            .workbench()
            .restore_local_acp_scope(&db, SCOPE, fixture.owner, ORG)
            .expect("bind the original handle");
        fixture.approve(true);
        let revision = fixture
            .registry()
            .resolve(fixture.id, fixture.owner)
            .expect("approved profile")
            .revision();
        Self { fixture, db, revision }
    }

    fn claim(&self, id: &str) -> (String, String, Option<Vec<u8>>) {
        rusqlite::Connection::open(self.fixture.store_path())
            .expect("open history")
            .query_row(
                "select scope,status,run_token from custom_threads where id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("inspect the original claim")
    }

    fn restore(&self, wb: &Workbench, scope: &'static str) -> Result<()> {
        *self.fixture.host.3.lock().expect("set gateway scope") = scope;
        wb.set_scope(scope);
        wb.restore_local_acp_scope(&self.db, scope, self.fixture.owner, ORG)
    }

    async fn assert_resumes(&self, wb: &Workbench, id: &str, scope: &str) {
        let saved = wb.custom_acp_history().threads().expect("read moved history");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, id);
        let mut profiles = Profiles::open(&self.db, scope, self.fixture.owner, |_, _| self.fixture.values.clone())
            .expect("open moved registry");
        assert_eq!(
            profiles
                .resolve(self.fixture.id, self.fixture.owner)
                .expect("approval moved")
                .revision(),
            self.revision
        );
        let mut resumed = wb
            .start_local_acp_fixture(StartLocal::Resume { id }, &mut profiles, self.fixture.dir.path())
            .await
            .expect("resume the original native conversation");
        ready(&mut resumed).await;
        resumed.stop().await.expect("stop the resumed peer");
        assert!(
            self.fixture
                .trace()
                .iter()
                .any(|record| record["method"] == "session/load")
        );
    }
}

#[runtime_test(flavor = "current_thread")]
pub async fn restart_recovers_the_original_claim_only_after_the_previous_owner_exits() {
    let f = RecoveryFixture::new();
    let previous = f.fixture.workbench();
    let mut peer = f.fixture.fresh(&previous).await;
    ready(&mut peer).await;
    peer.stop().await.expect("save a resumable session");
    let id = peer.id();
    let mut profiles = f.fixture.registry();
    let (_, abandoned) = previous
        .custom_acp_history()
        .claim_resume(id, &mut profiles, true)
        .expect("leave a startup claim as if Desktop exited before cleanup");
    let original = f.claim(id);
    assert!(original.2.is_some());

    let restart = f.fixture.workbench();
    let refusal = f
        .restore(&restart, CURRENT)
        .expect_err("another workbench still owns the history");
    assert!(refusal.contains("owns these Code sessions"), "{refusal}");
    assert_eq!(f.claim(id), original, "a competing owner must never clear the claim");
    drop(previous);
    assert_eq!(f.claim(id), original, "the abandoned claim must survive owner exit");
    assert!(restart.custom_acp_history().finish(&abandoned).is_err());

    f.restore(&restart, CURRENT)
        .expect("recover the abandoned claim before moving");
    assert_eq!(f.claim(id), (CURRENT.into(), "interrupted".into(), None));
    f.assert_resumes(&restart, id, CURRENT).await;
}

#[runtime_test(flavor = "current_thread")]
pub async fn restart_completes_a_pending_move_before_renaming_to_the_current_handle() {
    let f = RecoveryFixture::new();
    let previous = f.fixture.workbench();
    let mut peer = f.fixture.fresh(&previous).await;
    ready(&mut peer).await;
    peer.stop().await.expect("save a resumable session");
    let id = peer.id();
    let owner = f.fixture.owner;
    let scope =
        crate::store::custom::HistoryScope::new(SCOPE, owner.installation, owner.user).expect("original history scope");
    let interrupted = Profiles::move_desktop_scope(&f.db, SCOPE, INTERMEDIATE, owner, ORG, false, || {
        assert_eq!(previous.store().move_custom_scope(&scope, INTERMEDIATE)?, 1);
        Err::<(), _>("Desktop exited after the history transaction".into())
    });
    assert!(interrupted.is_err());
    assert!(Profiles::open(&f.db, INTERMEDIATE, owner, |_, _| BTreeMap::new()).is_err());
    assert_eq!(f.claim(id).0, INTERMEDIATE);
    drop(previous);

    let restart = f.fixture.workbench();
    assert!(
        restart
            .restore_local_acp_scope(&f.db, INTERMEDIATE, owner, "another-org")
            .is_err(),
        "a reused handle cannot complete another organization's pending move"
    );
    assert_eq!(f.claim(id).0, INTERMEDIATE);
    f.restore(&restart, CURRENT)
        .expect("complete the interrupted move and move to the current handle");
    assert_eq!(f.claim(id).0, CURRENT);
    assert!(
        Profiles::pending_desktop_moves(&f.db, CURRENT, owner, ORG)
            .expect("inspect pending moves")
            .is_empty()
    );
    for stale in [SCOPE, INTERMEDIATE] {
        let mut profiles =
            Profiles::open(&f.db, stale, owner, |_, _| f.fixture.values.clone()).expect("open old registry");
        assert!(profiles.resolve(f.fixture.id, owner).is_none());
    }
    f.assert_resumes(&restart, id, CURRENT).await;
}

#[runtime_test(flavor = "current_thread")]
pub async fn rename_releases_the_reaped_claim_after_failed_exit_storage() {
    let f = RecoveryFixture::new();
    let wb = f.fixture.workbench();
    let mut peer = f.fixture.fresh(&wb).await;
    ready(&mut peer).await;
    peer.prompt("parallel-approval".into())
        .expect("start a turn with an approval");
    ask(&mut peer).await;
    let id = peer.id();
    let db = rusqlite::Connection::open(f.fixture.store_path()).expect("open history for failure injection");
    db.execute_batch(
        "create trigger fail_cleanup before update of run_token on custom_threads when new.run_token is null
         begin select raise(abort,'fixture cleanup storage failure'); end;",
    )
    .expect("fail the shutdown transaction");
    let error = peer.stop().await.expect_err("surface the exit storage error");
    assert!(error.contains("fixture cleanup storage failure"), "{error}");
    assert!(f.claim(id).2.is_some(), "the failed transaction leaves the exact claim");
    db.execute_batch("drop trigger fail_cleanup")
        .expect("restore storage writes");

    f.restore(&wb, CURRENT).expect("move after recovering the reaped claim");
    assert_eq!(f.claim(id), (CURRENT.into(), "interrupted".into(), None));
    f.assert_resumes(&wb, id, CURRENT).await;
}
