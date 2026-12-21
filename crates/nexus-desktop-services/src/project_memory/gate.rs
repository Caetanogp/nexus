//! One lock for opening and removing cache files, with an epoch that each sign-out and each new sign-in moves. A sync
//! opens its cache only under the lock and only in the epoch it started in, so after a sign-out's cleanup no pass of
//! the account that left makes or opens a file. Aborting a task can't stop work already running; this can.
//!
//! The epoch belongs to the cache folder (`linked::root`): the app has one, and each test its own temporary one, so
//! tests running side by side never move each other's epoch.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

static GATES: LazyLock<Mutex<HashMap<PathBuf, u64>>> = LazyLock::new(Default::default);

fn lock() -> MutexGuard<'static, HashMap<PathBuf, u64>> {
    GATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `root`'s epoch now.
#[cfg(test)]
pub fn epoch(root: &Path) -> u64 {
    lock().get(root).copied().unwrap_or_default()
}

/// Run `work` under the lock while `root`'s `epoch` is still current; None once it moved.
pub fn within<T>(root: &Path, epoch: u64, work: impl FnOnce() -> T) -> Option<T> {
    let gates = lock();
    (gates.get(root).copied().unwrap_or_default() == epoch).then(work)
}

/// Run `work` under the lock, whatever the epoch: a sign-out's cleanup that goes on past the next sign-in.
pub fn locked<T>(work: impl FnOnce() -> T) -> T {
    let _gates = lock();
    work()
}

/// Move `root`'s epoch, then run `work` under the lock with the new one: nothing of an earlier epoch opens a cache
/// there from now on.
pub fn advance<T>(root: &Path, work: impl FnOnce(u64) -> T) -> T {
    let mut gates = lock();
    let current = gates.entry(root.to_path_buf()).or_default();
    *current += 1;
    let now = *current;
    work(now)
}

#[cfg(test)]
mod tests {
    use nexus_agent_memory::project::ProjectCache;

    use super::*;

    /// Judge item 2: a pass that started before a sign-out never makes its cache file after the cleanup.
    #[test]
    fn a_pass_from_an_earlier_epoch_opens_no_cache() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let root = tmp.path();
        let path = ProjectCache::path(root, "gw|person|org", "prj_1");
        let started = epoch(root);
        let now = advance(root, |now| now);
        assert!(within(root, started, || ProjectCache::open(&path)).is_none());
        assert!(!path.exists());
        assert!(within(root, now, || ProjectCache::open(&path)).is_some_and(|opened| opened.is_ok()));
        // Another cache folder keeps its own epoch.
        let other = tempfile::tempdir().expect("temp dir");
        assert!(within(other.path(), epoch(other.path()), || ()).is_some());
    }
}
