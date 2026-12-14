//! Measures the Disk tab's worktrees and Nexus's folders on the background executor, one worktree at a time, so the
//! list fills in while the person reads it ("Measuring…" until then). Sizes stay in a cache for the app's life: a page
//! that opens again shows them at once, and a folder is walked again only after [`MAX_AGE`].

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::{Context, EventEmitter, Task};
use nexus_resources::disk::{self, SizeCache, WorktreeSize};
use nexus_workbench::cleanup::{self, Listed};

use crate::disk_rules::{Folders, WorktreeRow};

/// A size measured this recently is shown without measuring again.
pub const MAX_AGE: Duration = Duration::from_secs(10 * 60);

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
    /// A row or a folder got its numbers.
    Measured,
}

/// The Disk tab's rows and folders, as far as measured.
pub struct DiskScan {
    rows: Vec<WorktreeRow>,
    folders: Folders,
    /// The list was read at least once.
    listed: bool,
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
            _task: None,
        }
    }

    pub fn rows(&self) -> &[WorktreeRow] {
        &self.rows
    }

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    /// The worktrees were listed at least once (an empty list is then "no worktrees", not "reading").
    pub fn listed(&self) -> bool {
        self.listed
    }

    /// Show `listed` at once with what the cache knows, then measure the rest in the background. A scan already
    /// running stops: this one replaces it.
    pub fn scan(&mut self, listed: Vec<Listed>, roots: Roots, cx: &mut Context<Self>) {
        let review_root = roots.reviews.clone();
        let cached = sizes();
        self.rows = listed
            .into_iter()
            .map(|listed| {
                let path = PathBuf::from(&listed.path);
                let measured = cached.get(&path);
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
        self.listed = true;
        cx.notify();
        let jobs: Vec<Listed> = self.rows.iter().map(|row| row.listed.clone()).collect();
        self._task = Some(cx.spawn(async move |this, cx| {
            let background = cx.background_executor().clone();
            // Nexus's folders and the free space first: the head's total reads them.
            let found = background.spawn(async move { measure_folders(&roots) }).await;
            if this
                .update(cx, |this, cx| {
                    this.folders = found;
                    cx.emit(DiskScanEvent::Measured);
                    cx.notify();
                })
                .is_err()
            {
                return;
            }
            for listed in jobs {
                let path = listed.path.clone();
                let (measured, can_go) = background
                    .spawn(async move {
                        let dir = PathBuf::from(&listed.path);
                        let now = Instant::now();
                        let measured = cached_or(&sizes, &dir, now, || {
                            (disk::worktree_size(&dir), disk::output_changed(&dir).map(ms))
                        });
                        (Some(measured), cleanup::can_go(&listed))
                    })
                    .await;
                let kept = this.update(cx, |this, cx| {
                    if let Some(row) = this.rows.iter_mut().find(|row| row.listed.path == path) {
                        if let Some((size, changed)) = measured {
                            row.size = Some(size);
                            row.output_changed = changed;
                        }
                        row.can_go = Some(can_go);
                    }
                    cx.emit(DiskScanEvent::Measured);
                    cx.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
        }));
    }

    /// Rows that left the disk go from the list at once; the next scan confirms.
    pub fn drop_rows(&mut self, paths: &[String], cx: &mut Context<Self>) {
        self.rows.retain(|row| !paths.contains(&row.listed.path));
        for path in paths {
            forget(path);
        }
        cx.notify();
    }

    /// Set rows and folders as given: for tests and for a page drawn from known numbers.
    pub fn set(&mut self, rows: Vec<WorktreeRow>, folders: Folders) {
        self.rows = rows;
        self.folders = folders;
        self.listed = true;
    }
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
mod tests {
    use super::*;
    use gpui_kit::{AppContext as _, TestAppContext};

    #[gpui_kit::test]
    async fn measures_each_worktree_in_the_background_and_caches_it(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let root = std::env::temp_dir().join(format!("nexus-disk-scan-{}", std::process::id()));
        let dir = root.join("w");
        std::fs::create_dir_all(dir.join("target")).expect("dir");
        std::fs::write(dir.join("target/out"), vec![1u8; 64 * 1024]).expect("file");
        let listed = Listed {
            path: dir.to_string_lossy().into_owned(),
            branch: Some("nexus/w".into()),
            thread_id: None,
            title: None,
            archived: false,
            updated_at: None,
            // Live: can_go answers without git.
            live: true,
            missing: false,
        };
        let scan = cx.new(|_| DiskScan::new());
        let roots = Roots {
            worktrees: Some(root.clone()),
            data: vec![root.clone()],
            ..Roots::default()
        };
        scan.update(cx, |scan, cx| scan.scan(vec![listed.clone()], roots.clone(), cx));
        scan.read_with(cx, |scan, _| assert!(scan.rows()[0].size.is_none(), "measuring"));
        for _ in 0..50 {
            cx.run_until_parked();
            if scan.read_with(cx, |scan, _| scan.rows()[0].can_go.is_some()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        scan.read_with(cx, |scan, _| {
            let row = &scan.rows()[0];
            assert!(row.size.as_ref().is_some_and(|size| size.build >= 64 * 1024));
            assert_eq!(row.can_go, Some(cleanup::CanGo::InUse));
            assert!(scan.folders().data.is_some_and(|bytes| bytes >= 64 * 1024));
            assert!(scan.folders().free.is_some());
        });
        // Opened again: the size shows at once, from the cache.
        let again = cx.new(|_| DiskScan::new());
        again.update(cx, |scan, cx| scan.scan(vec![listed.clone()], roots, cx));
        again.read_with(cx, |scan, _| assert!(scan.rows()[0].size.is_some()));
        again.update(cx, |scan, cx| scan.drop_rows(std::slice::from_ref(&listed.path), cx));
        again.read_with(cx, |scan, _| assert!(scan.rows().is_empty()));
        assert!(sizes().get(&dir).is_none(), "a dropped row's size is forgotten");
        let _ = std::fs::remove_dir_all(&root);
    }
}
