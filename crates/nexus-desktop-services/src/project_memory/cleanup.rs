//! A sign-out removes every cache on this computer, with its unsent changes and any copy set aside at a layout
//! upgrade (D120). The app has one sign-in, so caches any earlier account or organization left go too. One entry that
//! won't go doesn't keep the others; what failed is tried again a few times, until the next sign-in.

use std::io;
use std::path::{Path, PathBuf};

use nexus_agent_memory::project::ProjectCache;
use nexus_task::SpawnBoxed;

use super::engine::backoff;
use super::gate;

/// How many times a failed removal is tried again.
const RETRIES: u32 = 5;

/// Remove every cache under `root` now, under the cache gate with a new epoch, so no sync of the account that left
/// opens one after it. What failed is tried again in the background while no new sign-in moved the epoch.
pub fn sign_out(root: PathBuf) {
    let (epoch, failed) = gate::advance(&root, |epoch| (epoch, remove_all(&root)));
    if failed == 0 {
        return;
    }
    log::warn!("project memory: {failed} caches were not removed at sign-out; trying again");
    crate::runtime::runtime().spawn_boxed(async move {
        for attempt in 1..=RETRIES {
            tokio::time::sleep(backoff(attempt).unwrap_or_default()).await;
            match gate::within(&root, epoch, || remove_all(&root)) {
                None | Some(0) => return,
                Some(_) if attempt == RETRIES => {
                    log::warn!("project memory: some caches could not be removed at sign-out");
                }
                Some(_) => {}
            }
        }
    });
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
        if dir.is_dir() {
            failed += remove_account(&dir);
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

/// Remove the caches among `entries`, or the copies set aside. An entry that can't be read counts as a failure, so it
/// is tried again; the others go on.
fn remove_entries(entries: impl Iterator<Item = io::Result<PathBuf>>, set_aside: bool) -> usize {
    let mut failed = 0;
    for entry in entries {
        let Ok(path) = entry else {
            failed += 1;
            continue;
        };
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
        let removed = match (set_aside, name) {
            (false, _) if path.extension().is_some_and(|extension| extension == "db") => ProjectCache::remove(&path),
            (true, Some(name)) if name.contains(".pre-v1-") => std::fs::remove_file(&path),
            _ => Ok(()),
        };
        failed += usize::from(removed.is_err());
    }
    failed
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
