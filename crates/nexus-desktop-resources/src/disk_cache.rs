//! The sizes the Disk tab measured, kept for the app's life, and the folders being measured right now. Two scans (two
//! windows, or a scan again after clearing output) ask for the same folder: the second waits for the first's walk and
//! takes its answer, so no folder is walked twice at once.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use nexus_resources::disk::{SizeCache, WorktreeSize};

/// A size measured this recently is shown without measuring again.
pub const MAX_AGE: Duration = Duration::from_secs(10 * 60);

/// A worktree's size and when its build output last changed (ms since the epoch).
pub type Measured = (WorktreeSize, Option<i64>);

static SIZES: LazyLock<Mutex<SizeCache<Measured>>> = LazyLock::new(|| Mutex::new(SizeCache::new(MAX_AGE)));
static FOLDERS: LazyLock<Mutex<SizeCache<u64>>> = LazyLock::new(|| Mutex::new(SizeCache::new(MAX_AGE)));
pub static SIZES_BUSY: InFlight = InFlight::new();
pub static FOLDERS_BUSY: InFlight = InFlight::new();

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn sizes() -> MutexGuard<'static, SizeCache<Measured>> {
    lock(&SIZES)
}

pub fn folders() -> MutexGuard<'static, SizeCache<u64>> {
    lock(&FOLDERS)
}

/// Folders a walk is measuring now. A second asker waits on `done` until the walk ends.
pub struct InFlight {
    busy: Mutex<Option<HashSet<PathBuf>>>,
    done: Condvar,
}

impl InFlight {
    pub const fn new() -> Self {
        Self {
            busy: Mutex::new(None),
            done: Condvar::new(),
        }
    }
}

/// Takes `dir` off the busy set when its walk ends, even if the walk panicked, and wakes those who wait for it.
struct Release<'a> {
    in_flight: &'a InFlight,
    dir: &'a Path,
}

impl Drop for Release<'_> {
    fn drop(&mut self) {
        if let Some(busy) = lock(&self.in_flight.busy).as_mut() {
            busy.remove(self.dir);
        }
        self.in_flight.done.notify_all();
    }
}

/// The cached size of `dir` while fresh, else `measure` it and cache that. When another walk measures `dir` now, wait
/// for it and take its answer. The cache's lock is never held while measuring: a walk takes seconds.
pub fn cached_or<T: Clone + 'static>(
    cache: &impl Fn() -> MutexGuard<'static, SizeCache<T>>,
    in_flight: &InFlight,
    dir: &Path,
    now: Instant,
    measure: impl FnOnce() -> T,
) -> T {
    let mut busy = lock(&in_flight.busy);
    loop {
        // The busy set's lock is held while the cache is read, so a walk that ends in between is not missed.
        let known = {
            let cache = cache();
            (!cache.stale(dir, now)).then(|| cache.get(dir)).flatten()
        };
        if let Some(known) = known {
            return known;
        }
        if !busy.as_ref().is_some_and(|set| set.contains(dir)) {
            break;
        }
        busy = in_flight
            .done
            .wait(busy)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    busy.get_or_insert_with(HashSet::new).insert(dir.to_path_buf());
    drop(busy);
    let _release = Release { in_flight, dir };
    let size = measure();
    cache().put(dir.to_path_buf(), now, size.clone());
    size
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    static CACHE: LazyLock<Mutex<SizeCache<u64>>> = LazyLock::new(|| Mutex::new(SizeCache::new(MAX_AGE)));
    static BUSY: InFlight = InFlight::new();

    #[test]
    fn two_askers_for_one_folder_walk_it_once() {
        let walks = AtomicUsize::new(0);
        let dir = Path::new("/w/shared");
        let now = Instant::now();
        let (started, walking) = std::sync::mpsc::channel();
        let ask = |started: Option<std::sync::mpsc::Sender<()>>| {
            cached_or(&|| lock(&CACHE), &BUSY, dir, now, || {
                walks.fetch_add(1, Ordering::SeqCst);
                if let Some(started) = started {
                    let _ = started.send(());
                }
                std::thread::sleep(Duration::from_millis(50));
                42u64
            })
        };
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| ask(Some(started)));
            // The second asks only once the first walk is under way: it waits, or finds the answer cached.
            walking.recv().expect("the first walk starts");
            let second = scope.spawn(|| ask(None));
            (first.join().expect("first"), second.join().expect("second"))
        });
        assert_eq!((first, second), (42, 42));
        assert_eq!(walks.load(Ordering::SeqCst), 1, "the second waited for the first");
    }
}
