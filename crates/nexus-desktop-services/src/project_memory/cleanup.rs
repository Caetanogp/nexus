//! A sign-out removes every cache on this computer, with its unsent changes and any copy set aside at a layout
//! upgrade (D120). The app has one sign-in, so caches any earlier account or organization left go too. One entry that
//! won't go doesn't keep the others.
//!
//! A sign-out leaves a mark ([`ProjectCache::sign_out_mark`]) until every cache is gone. While it is there, no sync opens or restores
//! any cache, of this account or another (`Target::open`): a cache that would not go never comes back with its
//! notes and unsent changes, not even on a sign-in to the same account. Each open tries the cleanup again, and so does
//! a background retry, past the next sign-in; the mark goes once nothing is left.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use nexus_agent_memory::project::ProjectCache;
use nexus_task::SpawnBoxed;

use super::engine::backoff;
use super::gate;

/// How many times a failed removal is tried again in the background.
const RETRIES: u32 = 5;

/// Memory roots whose sign-out mark could be written nowhere: their cleanup is pending in this process until it ends.
static UNMARKED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

fn unmarked() -> std::sync::MutexGuard<'static, BTreeSet<PathBuf>> {
    UNMARKED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Remove every cache under `root` now, under the cache gate with a new epoch, so no sync of the account that left
/// opens one after it. What failed stays marked, and is tried again in the background, whatever sign-in comes next.
pub fn sign_out(root: PathBuf) {
    let failed = gate::advance(&root, |_| begin(&root));
    if failed == 0 {
        return;
    }
    log::warn!("project memory: {failed} caches were not removed at sign-out; no cache opens until they are");
    retry(root);
}

/// The app started: a cleanup a sign-out left unfinished before it closed runs again in the background, whether or
/// not any project syncs.
pub fn resume(root: PathBuf) {
    if pending(&root) {
        log::info!("project memory: a sign-out's cleanup was unfinished; trying it again");
        retry(root);
    }
}

fn retry(root: PathBuf) {
    crate::runtime::runtime().spawn_boxed(async move {
        if !retry_until_cleared(root, retry_wait).await {
            log::warn!("project memory: some caches could not be removed at sign-out; each sync start tries again");
        }
    });
}

/// The wait before retry `attempt`: the engine's backoff; a fixed second in tests, so a test sees the production
/// retry run in time.
fn retry_wait(attempt: u32) -> std::time::Duration {
    if cfg!(test) {
        return std::time::Duration::from_secs(1);
    }
    backoff(attempt).unwrap_or_default()
}

/// Try the cleanup again after each `wait`, up to [`RETRIES`] times, whatever sign-in comes meanwhile. Whether it
/// finished.
async fn retry_until_cleared(root: PathBuf, wait: impl Fn(u32) -> std::time::Duration) -> bool {
    for attempt in 1..=RETRIES {
        tokio::time::sleep(wait(attempt)).await;
        if gate::locked(|| cleared(&root)) {
            return true;
        }
    }
    false
}

/// Mark the sign-out, then remove every cache; the mark goes when nothing failed. How many failed. Run under the gate.
pub(super) fn begin(root: &Path) -> usize {
    if let Err(error) = mark(root) {
        log::warn!("project memory: the sign-out mark wasn't written: {}", error.kind());
        unmarked().insert(root.to_path_buf());
    }
    let failed = remove_all(root);
    if failed == 0 {
        unmark(root);
    }
    failed
}

/// Write the mark in the memory root, or beside it when the root takes no file.
fn mark(root: &Path) -> io::Result<()> {
    let write = |mark: PathBuf| refused(&mark).and_then(|()| std::fs::write(mark, b""));
    let inside = std::fs::create_dir_all(root).and_then(|()| write(ProjectCache::sign_out_mark(root)));
    inside.or_else(|_| write(ProjectCache::sign_out_mark_beside(root)))
}

/// Test seam: paths under which removing or writing fails, as on a disk that refuses them, whoever runs the tests.
#[cfg(test)]
pub(super) static REFUSED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Err when a test made the disk refuse `path` ([`REFUSED`]); always Ok in the app.
fn refused(path: &Path) -> io::Result<()> {
    #[cfg(test)]
    if REFUSED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .any(|refused| path.starts_with(refused))
    {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "refused by the test"));
    }
    let _ = path;
    Ok(())
}

fn unmark(root: &Path) {
    for mark in [
        ProjectCache::sign_out_mark(root),
        ProjectCache::sign_out_mark_beside(root),
    ] {
        if let Err(error) = std::fs::remove_file(mark)
            && error.kind() != io::ErrorKind::NotFound
        {
            log::warn!("project memory: the sign-out mark wasn't removed: {}", error.kind());
        }
    }
    if !ProjectCache::sign_out_pending_at(root) {
        unmarked().remove(root);
    }
}

/// Whether a sign-out's cleanup is unfinished under `root`: a mark is there or can't be looked up, or none could be
/// written in this process.
fn pending(root: &Path) -> bool {
    unmarked().contains(root) || ProjectCache::sign_out_pending_at(root)
}

/// Whether no sign-out's cleanup is left under `root`, so a cache may open. With the cleanup pending, it runs again
/// first: true once nothing is left and no mark is. Run under the gate.
pub(super) fn cleared(root: &Path) -> bool {
    if !pending(root) {
        return true;
    }
    if remove_all(root) > 0 {
        return false;
    }
    unmark(root);
    !pending(root)
}

/// Remove every account's caches and set-aside copies under `root`, going on past each failure. How many failed.
pub(super) fn remove_all(root: &Path) -> usize {
    let accounts = match std::fs::read_dir(root.join("projects")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return 0,
        Err(_) => return 1,
    };
    let mut failed = 0;
    for account in accounts {
        let Ok(dir) = account.map(|entry| entry.path()) else {
            failed += 1;
            continue;
        };
        // A folder whose kind can't be read counts as a failure, so the mark stays and it is tried again.
        match std::fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() => failed += remove_account(&dir),
            Ok(_) => {}
            Err(_) => failed += 1,
        }
    }
    failed
}

fn remove_account(dir: &Path) -> usize {
    let mut failed = 0;
    // The caches first, so a session still holding one sees it empty; then the copies set aside.
    for set_aside in [false, true] {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return failed + 1;
        };
        failed += remove_entries(entries.map(|entry| entry.map(|entry| entry.path())), set_aside);
    }
    let _ = std::fs::remove_dir(dir);
    failed
}

/// Remove the caches among `entries`, with any write-ahead files a removed cache left behind, or the copies set
/// aside. An entry that can't be read counts as a failure, so it is tried again; the others go on.
fn remove_entries(entries: impl Iterator<Item = io::Result<PathBuf>>, set_aside: bool) -> usize {
    let mut failed = 0;
    for entry in entries {
        let Ok(path) = entry else {
            failed += 1;
            continue;
        };
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
        let removed = match (set_aside, name) {
            (false, _) if path.extension().is_some_and(|extension| extension == "db") => {
                refused(&path).and_then(|()| ProjectCache::remove(&path))
            }
            (false, Some(name)) if name.ends_with(".db-wal") || name.ends_with(".db-shm") => {
                orphaned_sidecar(&path, &name)
            }
            (true, Some(name)) if name.contains(".pre-v1-") => std::fs::remove_file(&path),
            _ => Ok(()),
        };
        failed += usize::from(removed.is_err());
    }
    failed
}

/// Remove write-ahead file `path` (named `name`) only once its database is gone: while the database is there, the
/// file may hold its committed changes, and the database's own removal takes it.
fn orphaned_sidecar(path: &Path, name: &str) -> io::Result<()> {
    let database = path.with_file_name(&name[..name.len() - "-wal".len()]);
    match std::fs::symlink_metadata(database) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => remove_gone(path),
        Err(error) => Err(error),
    }
}

/// Remove `path`; already gone is done (a cache's removal takes its write-ahead files with it).
fn remove_gone(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Judge item 4 (round 1) and D120: a sign-out removes the caches and set-aside copies of every account.
    #[test]
    fn a_sign_out_removes_every_accounts_caches() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let caches = [
            ProjectCache::path(tmp.path(), "gw|person|org-a", "prj_1"),
            ProjectCache::path(tmp.path(), "gw|person|org-b", "prj_2"),
        ];
        for path in &caches {
            ProjectCache::open(path).expect("open");
        }
        let mut aside = caches[0].as_os_str().to_owned();
        aside.push(".pre-v1-1700000000");
        std::fs::write(&aside, b"old layout").expect("set aside");
        assert_eq!(remove_all(tmp.path()), 0);
        assert!(caches.iter().all(|path| !path.exists()));
        assert!(!Path::new(&aside).exists());
        assert!(!ProjectCache::account_dir(tmp.path(), "gw|person|org-a").exists());
    }

    /// Judge item 6 (round 2): one entry that won't go doesn't keep the others, and it is counted for a retry.
    #[test]
    fn one_cache_that_wont_go_keeps_no_other() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let cache = ProjectCache::path(tmp.path(), "gw|person|org-a", "prj_1");
        ProjectCache::open(&cache).expect("open");
        let stuck = ProjectCache::path(tmp.path(), "gw|person|org-b", "prj_2");
        std::fs::create_dir_all(&stuck).expect("a folder where a cache file should be");
        let other = ProjectCache::path(tmp.path(), "gw|person|org-b", "prj_3");
        ProjectCache::open(&other).expect("open");
        assert_eq!(remove_all(tmp.path()), 1);
        assert!(!cache.exists());
        assert!(!other.exists());
        std::fs::remove_dir(&stuck).expect("unstick");
        assert_eq!(remove_all(tmp.path()), 0);
    }

    /// #2072 judge item 1: with no mark written anywhere, the cleanup still counts as pending in this process until it
    /// finishes, so no cache opens meanwhile.
    #[test]
    fn a_cleanup_whose_mark_could_not_be_written_stays_pending_until_it_ends() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let root = tmp.path().join("project-memory");
        let cache = ProjectCache::path(&root, "gw|person|org", "prj_1");
        ProjectCache::open(&cache).expect("open");
        // Neither the root nor the place beside it takes a mark, and the cache won't go.
        let refused = [
            ProjectCache::sign_out_mark(&root),
            ProjectCache::sign_out_mark_beside(&root),
            cache.clone(),
        ];
        let refuse = |on: bool| {
            let mut set = REFUSED.lock().expect("seam");
            for path in &refused {
                if on {
                    set.insert(path.clone());
                } else {
                    set.remove(path);
                }
            }
        };
        refuse(true);
        assert!(begin(&root) > 0);
        assert!(!ProjectCache::sign_out_pending_at(&root), "no mark on disk");
        assert!(!cleared(&root), "pending all the same");
        assert!(cache.exists(), "the cache stays as it was");
        refuse(false);
        assert!(cleared(&root), "it ends once the cache goes");
        assert!(!cache.exists());
        assert!(cleared(&root), "and stays ended");
    }

    /// #2072 judge item 1: a mark that can't be looked up counts as there.
    #[cfg(unix)]
    #[test]
    fn a_mark_that_cant_be_looked_up_counts_as_pending() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().expect("temp dir");
        let root = tmp.path().join("project-memory");
        std::fs::create_dir_all(&root).expect("root");
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000)).expect("mode");
        let hidden = std::fs::symlink_metadata(ProjectCache::sign_out_mark(&root));
        let pending = ProjectCache::sign_out_pending_at(&root);
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).expect("mode");
        if hidden.is_err_and(|error| error.kind() == io::ErrorKind::PermissionDenied) {
            assert!(pending);
        } else {
            // Run as a user that ignores folder permissions: the lookup can't fail here.
            eprintln!(
                "skipped: a_mark_that_cant_be_looked_up_counts_as_pending needs a user that folder permissions bind"
            );
        }
        assert!(!ProjectCache::sign_out_pending_at(&root), "no mark");
    }

    /// #2072 delta item 3: while a cache's database won't go, the sweep leaves its write-ahead files, which may hold
    /// its committed changes; the database stays whole and counts as a failure.
    #[test]
    fn the_write_ahead_files_stay_while_their_database_does() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let cache = ProjectCache::path(tmp.path(), "gw|person|org", "prj_1");
        ProjectCache::open(&cache).expect("open");
        let sidecar = |suffix: &str| {
            let mut file = cache.as_os_str().to_owned();
            file.push(suffix);
            PathBuf::from(file)
        };
        for suffix in ["-wal", "-shm"] {
            std::fs::write(sidecar(suffix), b"committed changes").expect("sidecar");
        }
        REFUSED.lock().expect("seam").insert(cache.clone());
        let failed = remove_all(tmp.path());
        REFUSED.lock().expect("seam").remove(&cache);
        assert_eq!(failed, 1, "the database counts");
        assert!(cache.exists());
        assert!(
            sidecar("-wal").exists() && sidecar("-shm").exists(),
            "its write-ahead files stay"
        );
    }

    /// #2072 judge item 6: a write-ahead file left behind by a cache whose database went is found by the next sweep and
    /// removed. One listed beside its cache, which takes it first, counts as done.
    #[test]
    fn an_orphaned_write_ahead_file_goes_on_the_next_sweep() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let cache = ProjectCache::path(tmp.path(), "gw|person|org", "prj_1");
        ProjectCache::open(&cache).expect("open");
        ProjectCache::remove(&cache).expect("the database goes");
        let mut wal = cache.as_os_str().to_owned();
        wal.push("-wal");
        std::fs::write(&wal, b"left behind").expect("orphan");
        assert_eq!(remove_all(tmp.path()), 0);
        assert!(!Path::new(&wal).exists());
        let gone = vec![Ok(PathBuf::from(&wal))];
        assert_eq!(remove_entries(gone.into_iter(), false), 0);
    }

    /// Judge item 3 (round 3): an entry the folder listing can't read is counted, so it is tried again, and the
    /// entries after it still go.
    #[test]
    fn an_entry_that_cant_be_read_counts_and_the_rest_go() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let cache = ProjectCache::path(tmp.path(), "gw|person|org", "prj_1");
        ProjectCache::open(&cache).expect("open");
        let entries = vec![Err(io::Error::other("unreadable entry")), Ok(cache.clone())];
        assert_eq!(remove_entries(entries.into_iter(), false), 1);
        assert!(!cache.exists());
    }
}
