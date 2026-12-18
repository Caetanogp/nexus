//! One archive on every device: a synced session archived here is archived in Gateway, and one archived elsewhere is
//! archived here.
use super::*;
use crate::ThreadPatch;

const THREAD: &str = "thread-archive";

fn archive(f: &Fixture, archived: bool) {
    f.wb.update(
        THREAD,
        ThreadPatch {
            archived: Some(archived),
            ..Default::default()
        },
    )
    .expect("archive");
}

fn archived_here(f: &Fixture) -> bool {
    f.wb.record(THREAD).expect("thread").summary.archived
}

/// A synced session that Gateway lists as not archived, and has been compared once.
fn synced() -> (Fixture, String) {
    let f = Fixture::new();
    f.thread(THREAD);
    let sync_id = f.target(THREAD).sync_id;
    *f.backend.archives.lock().expect("archives") = Some(HashMap::from([(sync_id.clone(), false)]));
    (f, sync_id)
}

fn there(f: &Fixture, sync_id: &str) -> Option<bool> {
    f.backend
        .archives
        .lock()
        .expect("archives")
        .as_ref()
        .and_then(|archives| archives.get(sync_id).copied())
}

#[tokio::test]
async fn a_session_archived_here_is_archived_in_gateway_and_brought_back_there_too() {
    let (f, sync_id) = synced();
    assert_eq!(f.wb.sync_archives_once().await, 0, "both sides agree: nothing to do");
    assert!(f.backend.archive_calls.lock().expect("calls").is_empty());

    archive(&f, true);
    assert_eq!(f.wb.sync_archives_once().await, 1);
    assert_eq!(there(&f, &sync_id), Some(true));
    assert_eq!(f.wb.sync_archives_once().await, 0, "agreed: no second call");

    archive(&f, false);
    assert_eq!(f.wb.sync_archives_once().await, 1);
    assert_eq!(there(&f, &sync_id), Some(false));
    assert_eq!(
        *f.backend.archive_calls.lock().expect("calls"),
        vec![(sync_id.clone(), true), (sync_id, false)]
    );
}

#[tokio::test]
async fn a_session_archived_elsewhere_is_archived_here_and_brought_back_here_too() {
    let (f, sync_id) = synced();
    f.wb.sync_archives_once().await;

    f.backend
        .archives
        .lock()
        .expect("archives")
        .as_mut()
        .expect("listed")
        .insert(sync_id.clone(), true);
    assert_eq!(f.wb.sync_archives_once().await, 1);
    assert!(archived_here(&f));

    f.backend
        .archives
        .lock()
        .expect("archives")
        .as_mut()
        .expect("listed")
        .insert(sync_id, false);
    assert_eq!(f.wb.sync_archives_once().await, 1);
    assert!(!archived_here(&f));
    assert!(
        f.backend.archive_calls.lock().expect("calls").is_empty(),
        "a pull never pushes back"
    );
}

#[tokio::test]
async fn before_a_first_comparison_an_archive_on_either_side_wins() {
    let (f, sync_id) = synced();
    archive(&f, true);
    assert_eq!(f.wb.sync_archives_once().await, 1);
    assert_eq!(there(&f, &sync_id), Some(true), "archived here before: archived there");
}

#[tokio::test]
async fn a_failed_archive_call_is_tried_again_at_the_next_comparison() {
    let (f, sync_id) = synced();
    f.wb.sync_archives_once().await;
    archive(&f, true);
    f.backend.archive_failure.store(true, Ordering::SeqCst);
    assert_eq!(f.wb.sync_archives_once().await, 0);
    assert_eq!(there(&f, &sync_id), Some(false));
    assert_eq!(f.wb.sync_archives_once().await, 1);
    assert_eq!(there(&f, &sync_id), Some(true));
}

#[tokio::test]
async fn an_older_gateway_or_an_unlisted_session_changes_nothing() {
    let (f, sync_id) = synced();
    f.wb.sync_archives_once().await;
    archive(&f, true);

    // A Gateway before archives does not say: nothing moves, either way.
    *f.backend.archives.lock().expect("archives") = None;
    assert_eq!(f.wb.sync_archives_once().await, 0);
    // Gateway does not list it (deleted there): it is not read as brought back.
    *f.backend.archives.lock().expect("archives") = Some(HashMap::new());
    assert_eq!(f.wb.sync_archives_once().await, 0);
    assert!(archived_here(&f));
    assert!(f.backend.archive_calls.lock().expect("calls").is_empty());

    // Listed again: the archive made here meanwhile goes out.
    *f.backend.archives.lock().expect("archives") = Some(HashMap::from([(sync_id.clone(), false)]));
    assert_eq!(f.wb.sync_archives_once().await, 1);
    assert_eq!(there(&f, &sync_id), Some(true));
}

#[tokio::test]
async fn no_archive_moves_when_the_local_cache_is_off_or_sync_is_signed_out() {
    let (f, _) = synced();
    f.wb.sync_archives_once().await;
    archive(&f, true);
    f.backend.allowed.store(false, Ordering::SeqCst);
    assert_eq!(f.wb.sync_archives_once().await, 0);
    f.backend.allowed.store(true, Ordering::SeqCst);
    *f.host.0.lock().expect("backend") = None;
    assert_eq!(f.wb.sync_archives_once().await, 0);
    assert!(f.backend.archive_calls.lock().expect("calls").is_empty());
}

/// The person deletes the session on another device: Gateway stops listing it and keeps its deletion.
fn delete_elsewhere(f: &Fixture, sync_id: &str) {
    if let Some(archives) = f.backend.archives.lock().expect("archives").as_mut() {
        archives.remove(sync_id);
    }
    f.backend
        .server
        .lock()
        .expect("server")
        .deleted
        .push(sync_id.to_string());
}

#[tokio::test]
async fn a_session_deleted_elsewhere_is_deleted_here() {
    let (f, sync_id) = synced();
    f.wb.sync_archives_once().await;

    delete_elsewhere(&f, &sync_id);
    assert_eq!(f.wb.sync_archives_once().await, 1);
    assert!(!f.wb.has_thread(THREAD));
    assert_eq!(f.wb.sync_archives_once().await, 0, "gone here: nothing left to compare");
}

#[tokio::test]
async fn a_session_gateway_does_not_list_but_never_deleted_stays() {
    let (f, _) = synced();
    f.wb.sync_archives_once().await;

    // Not listed (past the pages read, or its first upload not landed), and no deletion kept: a 404, not a 410.
    *f.backend.archives.lock().expect("archives") = Some(HashMap::new());
    assert_eq!(f.wb.sync_archives_once().await, 0);
    assert!(f.wb.has_thread(THREAD));
}

#[tokio::test]
async fn each_comparison_asks_about_a_few_unlisted_sessions_and_the_next_one_goes_on() {
    let f = Fixture::new();
    *f.backend.archives.lock().expect("archives") = Some(HashMap::new());
    let total = super::super::archive::DELETION_PROBES + 2;
    for n in 0..total {
        let id = format!("thread-gone-{n}");
        f.thread(&id);
        let sync_id = f.target(&id).sync_id;
        f.backend.server.lock().expect("server").deleted.push(sync_id);
    }
    assert_eq!(f.wb.sync_archives_once().await, super::super::archive::DELETION_PROBES);
    assert_eq!(f.wb.sync_archives_once().await, 2);
    assert!((0..total).all(|n| !f.wb.has_thread(&format!("thread-gone-{n}"))));
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = crate::process::command("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A synced session whose worktree holds an unpushed commit and an uncommitted file, deleted on another device.
/// Returns the repository and the worktree.
async fn deleted_elsewhere_with_work(f: &Fixture) -> (std::path::PathBuf, std::path::PathBuf) {
    let repo = f.root.join("repo");
    std::fs::create_dir_all(&repo).expect("repo");
    git(&repo, &["init", "--quiet"]);
    git(&repo, &["config", "user.name", "t"]);
    git(&repo, &["config", "user.email", "t@example.com"]);
    git(&repo, &["commit", "--quiet", "--allow-empty", "-m", "base"]);
    let project = f.wb.add_project(&repo).expect("project");
    let dir = f.root.join("worktree");
    git(
        &repo,
        &["worktree", "add", "--quiet", "-b", "nexus/gone", &dir.to_string_lossy()],
    );
    // A commit on no remote, then a change no commit holds: a delete here alone refuses both.
    git(&dir, &["commit", "--quiet", "--allow-empty", "-m", "only here"]);
    std::fs::write(dir.join("draft.txt"), "uncommitted").expect("draft");

    let mut record = super::record(THREAD, &f.backend.identity.scope);
    record.summary.project_id = project.id;
    record.summary.worktree = Some(crate::event::Worktree {
        path: dir.to_string_lossy().into(),
        branch: "nexus/gone".into(),
        base: "main".into(),
        removed: false,
        pull_request: None,
        pull_requests: Vec::new(),
        created_pull_requests: Vec::new(),
        review: None,
        changes: None,
    });
    f.wb.store().insert_thread(&record).expect("thread");
    f.wb.register_session_sync(THREAD, Some(&f.backend.identity));
    assert_eq!(
        f.wb.delete_thread(THREAD).await.expect_err("a delete here asks first"),
        crate::git::WORKTREE_UNCOMMITTED
    );

    let sync_id = f.target(THREAD).sync_id;
    *f.backend.archives.lock().expect("archives") = Some(HashMap::new());
    f.backend.server.lock().expect("server").deleted.push(sync_id);
    (repo, dir)
}

#[tokio::test]
async fn a_session_deleted_elsewhere_goes_and_its_work_is_kept_on_its_branch() {
    let f = Fixture::new();
    let (repo, dir) = deleted_elsewhere_with_work(&f).await;
    assert_eq!(f.wb.sync_archives_once().await, 1);
    assert!(!f.wb.has_thread(THREAD));
    assert!(!dir.exists(), "the worktree goes");
    let log = git(&repo, &["log", "--format=%s", "-2", "nexus/gone"]);
    let saved = super::super::archive::SAVED;
    assert_eq!(
        log,
        format!("{saved}\nonly here"),
        "the branch keeps the commit and the save"
    );
    assert_eq!(git(&repo, &["show", "nexus/gone:draft.txt"]), "uncommitted");
}

#[tokio::test]
async fn a_session_whose_changes_cannot_be_committed_stays() {
    let f = Fixture::new();
    let (repo, dir) = deleted_elsewhere_with_work(&f).await;
    // The person's pre-commit hook refuses: nothing is saved, so nothing is removed.
    let hook = repo.join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").expect("hook");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).expect("hook mode");
    }
    assert_eq!(f.wb.sync_archives_once().await, 0);
    assert!(f.wb.has_thread(THREAD));
    assert!(dir.join("draft.txt").exists(), "the uncommitted file stays");

    // Once the hook lets it through, the next comparison saves it and deletes the session.
    std::fs::remove_file(&hook).expect("hook");
    assert_eq!(f.wb.sync_archives_once().await, 1);
    assert!(!f.wb.has_thread(THREAD));
}
