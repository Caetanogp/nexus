//! Measures the Disk tab's worktrees, then Nexus's folders, on the background executor, [`PARALLEL`] worktrees at a
//! time, so the list fills in while the person reads it. Sizes stay in a cache for the app's life: a page that opens
//! again shows them at once, and a folder is walked again only after [`MAX_AGE`].
//!
//! The list keeps the order it had when the scan started, and sorts once when the scan ends ([`disk_rules::order`]).
//! What the tab draws from the rows (their order, the bar, "Safe to free now") is worked out when a row changes, not
//! each frame.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use futures::StreamExt as _;
use gpui_kit::{Context, EventEmitter, Task};
use nexus_resources::disk;
use nexus_workbench::cleanup::{self, CanGo, Listed};

use crate::disk_rules::{self, Breakdown, DiskSort, Folders, SafeToFree, ScanPhase, ScanProgress, WorktreeRow};

#[path = "disk_cache.rs"]
mod cache;

pub use cache::MAX_AGE;
use cache::{FOLDERS_BUSY, Measured, SIZES_BUSY, cached_or, folders, sizes};

/// How many worktrees are measured at once: enough to keep the disk busy, few enough to leave the app's threads free.
pub const PARALLEL: usize = 3;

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
    /// What the tab draws, worked out in [`DiskScan::refresh`] when the rows change.
    drawn: Drawn,
    _task: Option<Task<()>>,
}

/// The rows as the tab draws them, and the numbers read from them.
#[derive(Default)]
struct Drawn {
    /// Bumped on each change, so the view knows when its copy is old.
    revision: u64,
    /// The rows in [`DiskScan::order`], keyed by path.
    sorted: Vec<(String, Rc<WorktreeRow>)>,
    breakdown: Breakdown,
    safe: SafeToFree,
    /// Each row's index by its session.
    by_session: HashMap<String, usize>,
    checked: usize,
    sized: usize,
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
            drawn: Drawn::default(),
            _task: None,
        }
    }

    pub fn rows(&self) -> &[WorktreeRow] {
        &self.rows
    }

    /// The rows in the order drawn, keyed by path: the sort's, held while measuring.
    pub fn sorted(&self) -> &[(String, Rc<WorktreeRow>)] {
        &self.drawn.sorted
    }

    /// Changes on each change to the rows, the folders or the order.
    pub fn revision(&self) -> u64 {
        self.drawn.revision
    }

    /// The breakdown bar from what is measured so far.
    pub fn breakdown(&self) -> &Breakdown {
        &self.drawn.breakdown
    }

    /// "Safe to free now" from what is measured and checked so far.
    pub fn safe(&self) -> &SafeToFree {
        &self.drawn.safe
    }

    /// The worktree of session `id`, if it has one.
    pub fn row_for_session(&self, id: &str) -> Option<&WorktreeRow> {
        self.drawn.by_session.get(id).and_then(|ix| self.rows.get(*ix))
    }

    /// Work out what the tab draws from the rows again. Call it after any change to the rows, folders or order.
    fn refresh(&mut self) {
        let drawn = &mut self.drawn;
        drawn.revision += 1;
        drawn.sorted = self
            .order
            .iter()
            .filter_map(|ix| self.rows.get(*ix))
            .map(|row| (row.listed.path.clone(), Rc::new(row.clone())))
            .collect();
        drawn.breakdown = disk_rules::breakdown(&self.rows, &self.folders);
        drawn.safe = disk_rules::safe_to_free(&self.rows, crate::disk_tab::now_ms());
        drawn.by_session = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(ix, row)| Some((row.listed.thread_id.clone()?, ix)))
            .collect();
        drawn.checked = self.rows.iter().filter(|row| row.can_go.is_some()).count();
        drawn.sized = self.rows.iter().filter(|row| row.size.is_some()).count();
    }

    /// Sort again, then refresh.
    fn reorder(&mut self) {
        self.order = disk_rules::order(&self.rows, self.sort);
        self.refresh();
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
        self.reorder();
    }

    pub fn progress(&self) -> ScanProgress {
        ScanProgress {
            listed_once: self.listed,
            phase: self.phase,
            listed: self.rows.len(),
            measured: self.rows.len() - self.unmeasured.len(),
            checked: self.drawn.checked,
            sized: self.drawn.sized,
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
        self.reorder();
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
        self.refresh();
    }

    /// Every row and folder is measured: sort once.
    pub(crate) fn finish(&mut self, at: Instant) {
        self.unmeasured.clear();
        self.phase = ScanPhase::Finished(at);
        self.reorder();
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
        self.refresh();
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
        self.phase = if done {
            ScanPhase::Finished(Instant::now())
        } else {
            ScanPhase::Measuring
        };
        self.reorder();
    }

    /// Mark rows that show an old size as measured again (opened over a stale cache): for tests.
    #[cfg(test)]
    pub(crate) fn set_stale(&mut self, paths: &[&str]) {
        self.unmeasured.extend(paths.iter().map(|path| path.to_string()));
        self.phase = ScanPhase::Measuring;
    }
}

/// One worktree's size, from the cache while fresh, and whether it can go. The worktree is walked once: the walk
/// finds its output folders, and only those are looked at again for when they last changed.
fn measure_row(listed: &Listed) -> (Measured, CanGo) {
    let dir = PathBuf::from(&listed.path);
    let measured = cached_or(&sizes, &SIZES_BUSY, &dir, Instant::now(), || {
        let size = disk::worktree_size(&dir);
        let changed = disk::output_changed_in(&dir, &size).map(ms);
        (size, changed)
    });
    (measured, cleanup::can_go(listed))
}

fn measure_folders(roots: &Roots) -> Folders {
    let now = Instant::now();
    let measure = |dirs: &[PathBuf]| -> Option<u64> {
        let mut total = 0;
        for dir in dirs {
            total += cached_or(&folders, &FOLDERS_BUSY, dir, now, || disk::dir_size(dir));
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
