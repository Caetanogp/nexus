use super::save::Prepared;
use super::*;
use rusqlite::Connection;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::PermissionsExt,
    time::{Duration, Instant},
};

struct Registry {
    _folder: tempfile::TempDir,
    executable: PathBuf,
    db: PathBuf,
    fixture: Fixture,
    authority: Authority,
    surface: Uuid,
    run: Arc<Run>,
}

impl Registry {
    fn new(run: Arc<Run>) -> Self {
        let temp = std::env::temp_dir()
            .canonicalize()
            .expect("resolve the test temp directory");
        let folder = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(temp)
            .unwrap();
        let executable = folder.path().join("fixture");
        fs::write(&executable, "fixture contents, never executed").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let db = folder.path().join("profiles.sqlite3");
        let fixture = Fixture::new();
        let authority = fixture.authority();
        let surface = fixture.surface();
        let draft = validate(
            &serde_json::json!({"version":1,"name":"Draft","protocol":"acp","command":executable}).to_string(),
        )
        .unwrap();
        assert!(matches!(fixture.submit(run.clone(), draft), Outcome::Pending));
        Self {
            _folder: folder,
            executable,
            db,
            fixture,
            authority,
            surface,
            run,
        }
    }

    fn open(&self) -> Profiles {
        Profiles::open(&self.db, &self.authority.scope, self.authority.local_scope, |_, _| {
            BTreeMap::new()
        })
        .unwrap()
    }

    fn prepare(&self) -> Prepared {
        let profiles = self.open();
        let review = self.fixture.review();
        let review = self
            .fixture
            .adapter
            .proposals
            .prepare_save(owner_epoch(&self.authority), &review, BTreeMap::new(), &profiles)
            .unwrap();
        Prepared {
            profiles: Mutex::new(Some(profiles)),
            review,
        }
    }

    fn rows(&self) -> i64 {
        Connection::open(&self.db)
            .unwrap()
            .query_row("select count(*) from acp_approvals", [], |row| row.get(0))
            .unwrap()
    }
}

use nexus_workbench::acp_profile::Profiles;

#[test]
fn revoked_grant_after_staging_rolls_back() {
    let live = Arc::new(AtomicBool::new(true));
    let flag = live.clone();
    let r = Registry::new(fixture_run("session", "run", move |_| flag.load(Ordering::SeqCst)));
    let prepared = r.prepare();
    live.store(false, Ordering::SeqCst);
    assert!(matches!(
        r.fixture.adapter.commit(r.surface, &r.authority, &prepared),
        Err(AcpProposalSaveError::Stale)
    ));
    assert_eq!(r.rows(), 0);
    assert!(r.fixture.adapter.live_pending(&r.authority).is_err());
    assert!(matches!(r.fixture.status(&r.run), Outcome::Unavailable));
}

#[test]
fn storage_failure_retries_the_exact_review_and_only_success_publishes_applied() {
    let r = Registry::new(fixture_run("session", "run", |_| true));
    let prepared = r.prepare();
    let db = Connection::open(&r.db).unwrap();
    db.execute_batch("create trigger fail_save after insert on acp_approvals begin select raise(abort,'fixture'); end")
        .unwrap();
    let commit = || r.fixture.adapter.commit(r.surface, &r.authority, &prepared);
    assert!(matches!(commit(), Err(AcpProposalSaveError::Retryable)));
    assert_eq!(r.rows(), 0);
    assert!(matches!(r.fixture.status(&r.run), Outcome::Pending));
    db.execute_batch("drop trigger fail_save").unwrap();
    let id = commit().unwrap();
    assert!(r.open().resolve(id, r.authority.local_scope).is_some());
    assert!(matches!(r.fixture.status(&r.run), Outcome::Applied));
    assert!(matches!(
        r.fixture.status(&fixture_run("session", "other", |_| true)),
        Outcome::Unavailable
    ));
}

#[test]
fn preview_change_requires_new_review_even_if_the_path_returns() {
    let r = Registry::new(fixture_run("session", "run", |_| true));
    let old = r.prepare();
    let moved = r.executable.with_extension("old");
    fs::rename(&r.executable, &moved).unwrap();
    let commit = |p| r.fixture.adapter.commit(r.surface, &r.authority, p);
    assert!(matches!(commit(&old), Err(AcpProposalSaveError::PreviewChanged)));
    fs::rename(moved, &r.executable).unwrap();
    assert!(matches!(commit(&old), Err(AcpProposalSaveError::Stale)));
    let fresh = r.prepare();
    assert!(matches!(commit(&old), Err(AcpProposalSaveError::Stale)));
    assert_eq!(r.rows(), 0);
    assert!(commit(&fresh).is_ok());
}

#[test]
fn decline_during_staging_prevents_the_insert() {
    let pause = Arc::new(AtomicBool::new(false));
    let (staged, ready) = std::sync::mpsc::channel();
    let (resume, wait) = std::sync::mpsc::channel();
    let wait = Mutex::new(wait);
    let flag = pause.clone();
    let r = Registry::new(fixture_run("session", "run", move |_| {
        if flag.swap(false, Ordering::SeqCst) {
            staged.send(()).unwrap();
            wait.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .expect("decline completed");
        }
        true
    }));
    let prepared = r.prepare();
    let adapter = &r.fixture.adapter;
    pause.store(true, Ordering::SeqCst);
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| adapter.commit(r.surface, &r.authority, &prepared));
        ready.recv_timeout(Duration::from_secs(5)).expect("insert staged");
        let decline = adapter.decline(&r.authority, r.surface, prepared.review.ticket(), || {
            adapter
                .proposals
                .decline_prepared(owner_epoch(&r.authority), &prepared.review)
        });
        resume.send(()).unwrap();
        decline.unwrap();
        assert!(matches!(worker.join().unwrap(), Err(AcpProposalSaveError::Stale)));
    });
    assert_eq!(r.rows(), 0);
    assert!(matches!(r.fixture.status(&r.run), Outcome::Declined));
}

#[test]
fn blocked_commit_releases_guards_and_finishes_only_for_the_original_account() {
    let live = Arc::new(AtomicBool::new(true));
    let flag = live.clone();
    let r = Registry::new(fixture_run("session", "run", move |_| flag.load(Ordering::SeqCst)));
    let prepared = r.prepare();
    let reader = Connection::open(&r.db).unwrap();
    reader.execute_batch("begin; select * from acp_approvals").unwrap();
    let probe = Connection::open(&r.db).unwrap();
    probe.busy_timeout(Duration::ZERO).unwrap();
    let adapter = &r.fixture.adapter;
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| adapter.commit(r.surface, &r.authority, &prepared));
        // A pending SQLite writer refuses new readers once it reaches COMMIT.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match probe.execute_batch("select * from acp_approvals") {
                Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) => break,
                result => result.unwrap(),
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(prepared.profiles.try_lock().is_ok());
        assert!(adapter.control.try_lock().is_ok());
        assert!(SESSION_AUTH_TRANSITION.try_write().is_ok());
        assert!(adapter.proposals.pending(owner_epoch(&r.authority)).is_none());
        assert!(matches!(r.fixture.status(&r.run), Outcome::Pending));
        live.store(false, Ordering::SeqCst);
        r.fixture.account("b");
        reader.execute_batch("rollback").unwrap();
        let id = worker.join().unwrap().expect("accepted save persisted");
        assert!(r.open().resolve(id, r.authority.local_scope).is_some());
        assert!(matches!(r.run.recorded(), Some(Outcome::Applied)));
        assert_eq!(r.fixture.receipt_count(), 0);
    });
    let stored: String = reader
        .query_row("select scope from acp_approvals", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, r.authority.scope);
    assert!(matches!(r.fixture.status(&r.run), Outcome::Unavailable));
    r.fixture.account("a");
    assert!(matches!(r.fixture.status(&r.run), Outcome::Unavailable));
}

#[test]
fn old_surface_cannot_commit_an_unchanged_review_after_remount() {
    let mut r = Registry::new(fixture_run("session", "run", |_| true));
    let prepared = r.prepare();
    let adapter = &r.fixture.adapter;
    adapter.unmount(r.surface);
    let (surface, receiver) = adapter.mount().unwrap();
    r.fixture.receiver = receiver;
    r.fixture.receiver.try_recv().expect("pending review");
    assert_eq!(adapter.pending_origin(r.surface).unwrap(), None);
    assert!(matches!(
        adapter.commit(r.surface, &r.authority, &prepared),
        Err(AcpProposalSaveError::Stale)
    ));
    assert_eq!(r.rows(), 0);
    let replacement = r.prepare();
    assert_eq!(replacement.review.ticket(), prepared.review.ticket());
    assert!(adapter.commit(surface, &r.authority, &replacement).is_ok());
    assert_eq!(adapter.pending_origin(surface).unwrap(), None);
    assert!(matches!(r.fixture.status(&r.run), Outcome::Applied));
}

#[test]
fn changed_preview_at_preparation_requires_fresh_review_to_decline() {
    let r = Registry::new(fixture_run("session", "run", |_| true));
    let review = r.fixture.review();
    let replacement = r.executable.with_extension("replacement");
    fs::rename(&r.executable, &replacement).unwrap();
    std::os::unix::fs::symlink(&replacement, &r.executable).unwrap();
    assert!(matches!(
        r.fixture
            .adapter
            .proposals
            .prepare_save(owner_epoch(&r.authority), &review, BTreeMap::new(), &r.open()),
        Err(SaveError::PreviewChanged)
    ));
    assert!(r.fixture.decline(r.surface, &review).is_err());
    assert_eq!(
        r.fixture.adapter.pending_origin(r.surface).unwrap(),
        Some(AcpProposalOrigin {
            session_id: "session".into(),
        })
    );
    let fresh = r.fixture.review();
    assert_eq!(
        fresh.preview().declaration().unwrap().resolved,
        replacement.canonicalize().unwrap()
    );
    r.fixture.decline(r.surface, &fresh).unwrap();
    assert_eq!(r.fixture.adapter.pending_origin(r.surface).unwrap(), None);
    assert!(matches!(r.fixture.status(&r.run), Outcome::Declined));
    assert_eq!(r.rows(), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn replacing_the_registry_before_acceptance_never_reports_applied() {
    let r = Registry::new(fixture_run("session", "run", |_| true));
    let prepared = r.prepare();
    let original = r.db.with_extension("original");
    fs::rename(&r.db, &original).unwrap();
    drop(r.open());
    let result = r.fixture.adapter.commit(r.surface, &r.authority, &prepared);
    assert!(matches!(result, Err(AcpProposalSaveError::Retryable)));
    assert!(matches!(r.fixture.status(&r.run), Outcome::Pending));
    assert_eq!(r.rows(), 0);
    let old_rows: i64 = Connection::open(original)
        .unwrap()
        .query_row("select count(*) from acp_approvals", [], |row| row.get(0))
        .unwrap();
    assert_eq!(old_rows, 0);
}
