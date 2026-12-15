//! Measures the Disk tab's worktrees, then Nexus's folders, on the background executor, [`PARALLEL`] worktrees at a
//! time, so the list fills in while the person reads it. Sizes stay in a cache for the app's life: a page that opens
//! again shows them at once, and a folder is walked again only after [`MAX_AGE`].
//!
//! The list keeps the order it had when the scan started, and sorts once when the scan ends ([`disk_rules::order`]).

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::StreamExt as _;
use gpui_kit::{Context, EventEmitter, Task};
use nexus_resources::disk::{self, SizeCache, WorktreeSize};
use nexus_workbench::cleanup::{self, CanGo, Listed};

use crate::disk_rules::{self, DiskSort, Folders, ScanPhase, ScanProgress, WorktreeRow};

/// A size measured this recently is shown without measuring again.
pub const MAX_AGE: Duration = Duration::from_secs(10 * 60);
/// How many worktrees are measured at once: enough to keep the disk busy, few enough to leave the app's threads free.
pub const PARALLEL: usize = 3;

/// A worktree's size and when its build output last changed (ms since the epoch).
type Measured = (WorktreeSize, Option<i64>);

static SIZES: LazyLock<Mutex<SizeCache<Measured>>> = LazyLock::new(|| Mutex::new(SizeCache::new(MAX_AGE)));
static FOLDERS: LazyLock<Mutex<SizeCache<u64>>> = LazyLock::new(|| Mutex::new(SizeCache::new(MAX_AGE)));

fn sizes() -> std::sync::MutexGuard<'static, SizeCache<Measured>> {
    SIZES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn folders() -> std::sync::MutexGuard<'static, SizeCache<u64>> {
    FOLDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Forget a worktree's size: its output was cleared, or it was removed.
pub fn forget(path: &str) {
    sizes().forget(Path::new(path));
}

/// Where Nexus keeps things on this computer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Roots {
    /// The worktrees folder (`~/nexus-worktrees`): its disk's free space is the page's.
    pub worktrees: Option<PathBuf>,
    /// The reviews folder (`~/nexus-reviews`): its worktrees are review copies.
    pub reviews: Option<PathBuf>,
    /// The sessions' store, attachments and logs.
    pub data: Vec<PathBuf>,
    /// The app's caches.
    pub cache: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DiskScanEvent {
    /// A row got its numbers.
    Row(String),
    /// Nexus's folders and the free space got theirs: the scan's last step.
    Folders,
}

/// The Disk tab's rows and folders, as far as measured.
pub struct DiskScan {
    rows: Vec<WorktreeRow>,
    folders: Folders,
    /// The list was read at least once.
    listed: bool,
    phase: ScanPhase,
    /// Rows this scan still measures, by path. A row here may show a size from an older scan.
    unmeasured: HashSet<String>,
    /// Every row's size came from a fresh cache when the scan started.
    fresh: bool,
    sort: DiskSort,
    /// The rows' indexes in the order drawn. Held while measuring.
    order: Vec<usize>,
    _task: Option<Task<()>>,
}

impl EventEmitter<DiskScanEvent> for DiskScan {}

fn ms(at: SystemTime) -> i64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

impl Default for DiskScan {
    fn default() -> Self {
        Self::new()
    }
}

impl DiskScan {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            folders: Folders::default(),
            listed: false,
            phase: ScanPhase::Listing,
            unmeasured: HashSet::new(),
            fresh: false,
            sort: DiskSort::default(),
            order: Vec::new(),
            _task: None,
        }
    }

    pub fn rows(&self) -> &[WorktreeRow] {
        &self.rows
    }

    /// The rows in the order drawn: the sort's, held while measuring.
    pub fn sorted(&self) -> impl Iterator<Item = &WorktreeRow> {
        self.order.iter().filter_map(|ix| self.rows.get(*ix))
    }

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    /// The worktrees were listed at least once (an empty list is then "no worktrees", not "reading").
    pub fn listed(&self) -> bool {
        self.listed
    }

    pub fn sort(&self) -> DiskSort {
        self.sort
    }

    /// Sort the list now, even while measuring: the person asked for it.
    pub fn set_sort(&mut self, sort: DiskSort) {
        self.sort = sort;
        self.order = disk_rules::order(&self.rows, sort);
    }

    pub fn progress(&self) -> ScanProgress {
        ScanProgress {
            listed_once: self.listed,
            phase: self.phase,
            listed: self.rows.len(),
            measured: self.rows.len() - self.unmeasured.len(),
            checked: self.rows.iter().filter(|row| row.can_go.is_some()).count(),
            sized: self.rows.iter().filter(|row| row.size.is_some()).count(),
            fresh: self.fresh,
        }
    }

    /// The app is asked for the worktrees again. The rows shown stay until the answer lands.
    pub fn listing(&mut self, cx: &mut Context<Self>) {
        self.phase = ScanPhase::Listing;
        self._task = None;
        cx.notify();
    }

    /// The worktrees could not be listed: the tab says so, and offers to try again.
    pub fn list_failed(&mut self, error: String, cx: &mut Context<Self>) {
        log::warn!("resources: couldn't list worktrees: {error}");
        self.phase = ScanPhase::Failed;
        self._task = None;
        cx.notify();
    }

    /// Forget the cached sizes of the listed rows, so the next scan measures each again.
    pub fn forget_sizes(&self) {
        let mut cache = sizes();
        for row in &self.rows {
            cache.forget(Path::new(&row.listed.path));
        }
    }

    /// Show `listed` at once with what the cache knows, then measure the rest in the background, worktrees first and
    /// Nexus's folders last. A scan already running stops: this one replaces it.
    pub fn scan(&mut self, listed: Vec<Listed>, roots: Roots, cx: &mut Context<Self>) {
        let review_root = roots.reviews.clone();
        let now = Instant::now();
        let cached = sizes();
        let mut unmeasured = HashSet::new();
        self.rows = listed
            .into_iter()
            .map(|listed| {
                let path = PathBuf::from(&listed.path);
                let measured = cached.get(&path);
                if cached.stale(&path, now) {
                    unmeasured.insert(listed.path.clone());
                }
                WorktreeRow {
                    review: review_root.as_deref().is_some_and(|root| path.starts_with(root)),
                    size: measured.as_ref().map(|(size, _)| size.clone()),
                    output_changed: measured.and_then(|(_, at)| at),
                    can_go: None,
                    listed,
                }
            })
            .collect();
        drop(cached);
        self.fresh = unmeasured.is_empty();
        self.unmeasured = unmeasured;
        self.listed = true;
        self.phase = ScanPhase::Measuring;
        self.order = disk_rules::order(&self.rows, self.sort);
        cx.notify();
        let jobs: VecDeque<Listed> = self.rows.iter().map(|row| row.listed.clone()).collect();
        self._task = Some(cx.spawn(async move |this, cx| {
            let background = cx.background_executor().clone();
            let queue = Arc::new(Mutex::new(jobs));
            let (send, mut results) = futures::channel::mpsc::unbounded();
            // Each worker takes the next worktree until none is left. It stops once the page is gone: its sends fail.
            let workers: Vec<Task<()>> = (0..PARALLEL)
                .map(|_| {
                    let queue = queue.clone();
                    let send = send.clone();
                    background.spawn(async move {
                        loop {
                            let next = queue
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .pop_front();
                            let Some(listed) = next else { return };
                            let measured = measure_row(&listed);
                            if send.unbounded_send((listed.path, measured)).is_err() {
                                return;
                            }
                        }
                    })
                })
                .collect();
            drop(send);
            while let Some((path, (measured, can_go))) = results.next().await {
                let kept = this.update(cx, |this, cx| {
                    this.land(&path, measured, can_go);
                    cx.emit(DiskScanEvent::Row(path));
                    cx.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
            drop(workers);
            // Nexus's folders and the free space last: the worktrees are what the person acts on.
            let found = background.spawn(async move { measure_folders(&roots) }).await;
            this.update(cx, |this, cx| {
                this.folders = found;
                this.finish(Instant::now());
                cx.emit(DiskScanEvent::Folders);
                cx.notify();
            })
            .ok();
        }));
    }

    /// A row's numbers landed. The order holds: the row stays where it is until the scan ends.
    pub(crate) fn land(&mut self, path: &str, measured: Measured, can_go: CanGo) {
        if let Some(row) = self.rows.iter_mut().find(|row| row.listed.path == path) {
            row.size = Some(measured.0);
            row.output_changed = measured.1;
            row.can_go = Some(can_go);
        }
        self.unmeasured.remove(path);
    }

    /// Every row and folder is measured: sort once.
    pub(crate) fn finish(&mut self, at: Instant) {
        self.unmeasured.clear();
        self.phase = ScanPhase::Finished(at);
        self.order = disk_rules::order(&self.rows, self.sort);
    }

    /// Rows that left the disk go from the list at once; the next scan confirms. The others keep their places.
    pub fn drop_rows(&mut self, paths: &[String], cx: &mut Context<Self>) {
        let keep: Vec<bool> = self.rows.iter().map(|row| !paths.contains(&row.listed.path)).collect();
        let mut moved = vec![0; keep.len()];
        let mut next = 0;
        for (ix, kept) in keep.iter().enumerate() {
            moved[ix] = next;
            next += usize::from(*kept);
        }
        self.order = self
            .order
            .iter()
            .filter(|ix| keep.get(**ix).copied().unwrap_or(false))
            .map(|ix| moved[*ix])
            .collect();
        self.rows.retain(|row| !paths.contains(&row.listed.path));
        for path in paths {
            self.unmeasured.remove(path);
            forget(path);
        }
        cx.notify();
    }

    /// Set rows and folders as given: for tests and for a page drawn from known numbers. A row with no size or no
    /// "Can it go?" is still measuring; with none, the scan is finished.
    pub fn set(&mut self, rows: Vec<WorktreeRow>, folders: Folders) {
        self.unmeasured = rows
            .iter()
            .filter(|row| row.size.is_none())
            .map(|row| row.listed.path.clone())
            .collect();
        let done = rows.iter().all(|row| row.size.is_some() && row.can_go.is_some());
        self.rows = rows;
        self.folders = folders;
        self.listed = true;
        self.fresh = false;
        self.order = disk_rules::order(&self.rows, self.sort);
        self.phase = if done {
            ScanPhase::Finished(Instant::now())
        } else {
            ScanPhase::Measuring
        };
    }

    /// Mark rows that show an old size as measured again (opened over a stale cache): for tests.
    #[cfg(test)]
    pub(crate) fn set_stale(&mut self, paths: &[&str]) {
        self.unmeasured.extend(paths.iter().map(|path| path.to_string()));
        self.phase = ScanPhase::Measuring;
    }
}

/// One worktree's size, from the cache while fresh, and whether it can go.
fn measure_row(listed: &Listed) -> (Measured, CanGo) {
    let dir = PathBuf::from(&listed.path);
    let measured = cached_or(&sizes, &dir, Instant::now(), || {
        (disk::worktree_size(&dir), disk::output_changed(&dir).map(ms))
    });
    (measured, cleanup::can_go(listed))
}

/// The cached size of `dir` while fresh, else `measure` it and cache that. The lock is never held while measuring:
/// a walk takes seconds, and taking the lock again inside one statement would deadlock.
fn cached_or<T: Clone + 'static>(
    cache: &impl Fn() -> std::sync::MutexGuard<'static, SizeCache<T>>,
    dir: &Path,
    now: Instant,
    measure: impl FnOnce() -> T,
) -> T {
    let known = {
        let cache = cache();
        (!cache.stale(dir, now)).then(|| cache.get(dir)).flatten()
    };
    if let Some(known) = known {
        return known;
    }
    let size = measure();
    cache().put(dir.to_path_buf(), now, size.clone());
    size
}

fn measure_folders(roots: &Roots) -> Folders {
    let now = Instant::now();
    let measure = |dirs: &[PathBuf]| -> Option<u64> {
        let mut total = 0;
        for dir in dirs {
            total += cached_or(&folders, dir, now, || disk::dir_size(dir));
        }
        Some(total)
    };
    Folders {
        data: measure(&roots.data),
        cache: measure(&roots.cache),
        free: roots.worktrees.as_deref().and_then(|dir| {
            // The folder may not exist yet: its nearest parent is on the same disk.
            dir.ancestors().find(|dir| dir.exists()).and_then(disk::free_bytes)
        }),
    }
}

#[cfg(test)]
#[path = "disk_scan_tests.rs"]
mod tests;
