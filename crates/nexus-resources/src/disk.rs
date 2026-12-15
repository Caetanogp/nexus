//! What a folder takes on disk, split by kind: a worktree's build output (`target/`, `dist/`), its dependencies
//! (`node_modules/`) and its source; or one of Nexus's own folders as a whole. Nothing measured disk size before the
//! Resources page; these walks run on a background thread, and the page caches what they find ([`SizeCache`]).
//!
//! Sizes are the blocks a file takes (`st_blocks`), as `du` counts, so a sparse file counts what it uses. Symbolic
//! links are not followed, and a hard link counts once per walk.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Folders a build makes again: the next build fills them.
pub const BUILD_DIRS: &[&str] = &["target", "dist"];
/// Folders a package manager fills again.
pub const DEPENDENCY_DIRS: &[&str] = &["node_modules"];

/// A worktree's size, split by kind. Bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeSize {
    pub build: u64,
    pub dependencies: u64,
    pub source: u64,
    /// Each build or dependency folder with its size, relative to the worktree (`target`, `web/node_modules`), the
    /// largest first.
    pub output: Vec<(String, u64)>,
}

impl WorktreeSize {
    pub fn total(&self) -> u64 {
        self.build + self.dependencies + self.source
    }

    /// What clearing the build output frees: build folders and dependencies.
    pub fn output_total(&self) -> u64 {
        self.build + self.dependencies
    }
}

/// The bytes a file's blocks take.
fn file_bytes(meta: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        meta.blocks() * 512
    }
    #[cfg(not(unix))]
    {
        meta.len()
    }
}

/// A file's identity for counting a hard link once.
fn inode(meta: &std::fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        (meta.nlink() > 1).then(|| (meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// Everything under `dir`, the folder itself included. A folder that can't be read counts as what was read.
pub fn dir_size(dir: &Path) -> u64 {
    let mut seen = HashSet::new();
    walk(dir, &mut seen)
}

fn walk(dir: &Path, seen: &mut HashSet<(u64, u64)>) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return 0;
    };
    let mut total = file_bytes(&meta);
    if !meta.is_dir() {
        return total;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return total;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            total += walk(&entry.path(), seen);
        } else if inode(&meta).is_none_or(|id| seen.insert(id)) {
            total += file_bytes(&meta);
        }
    }
    total
}

/// A worktree's size by kind. A `target`, `dist` or `node_modules` folder at any depth is output and is not looked
/// into further; `.git` (a worktree's is a file) counts as source.
pub fn worktree_size(dir: &Path) -> WorktreeSize {
    let mut size = WorktreeSize::default();
    let mut seen = HashSet::new();
    split(dir, dir, &mut size, &mut seen);
    size.output.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    size
}

fn split(root: &Path, dir: &Path, size: &mut WorktreeSize, seen: &mut HashSet<(u64, u64)>) {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return;
    };
    size.source += file_bytes(&meta);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        let path = entry.path();
        if !meta.is_dir() {
            if inode(&meta).is_none_or(|id| seen.insert(id)) {
                size.source += file_bytes(&meta);
            }
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let build = BUILD_DIRS.contains(&name.as_ref());
        let dependencies = DEPENDENCY_DIRS.contains(&name.as_ref());
        if build || dependencies {
            let bytes = walk(&path, seen);
            if build {
                size.build += bytes;
            } else {
                size.dependencies += bytes;
            }
            let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().into_owned();
            size.output.push((relative, bytes));
        } else {
            split(root, &path, size, seen);
        }
    }
}

/// The build and dependency folders of a worktree, as [`worktree_size`] finds them: what "Clear build output" removes.
pub fn output_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    find_output(dir, &mut found);
    found
}

fn find_output(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        if !kind.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if BUILD_DIRS.contains(&name.as_ref()) || DEPENDENCY_DIRS.contains(&name.as_ref()) {
            found.push(entry.path());
        } else if name != ".git" {
            find_output(&entry.path(), found);
        }
    }
}

/// When a folder's build output was last written: the newest change time among its build folders' own entries and
/// their direct children. None with no build output. A build writes there, so this tells output that sits idle.
pub fn output_changed(dir: &Path) -> Option<std::time::SystemTime> {
    newest_change(output_dirs(dir))
}

/// As [`output_changed`], for the output folders a [`worktree_size`] walk of `dir` already found: it stats only those
/// folders and does not walk the worktree again.
pub fn output_changed_in(dir: &Path, size: &WorktreeSize) -> Option<std::time::SystemTime> {
    newest_change(size.output.iter().map(|(relative, _)| dir.join(relative)))
}

fn newest_change(outputs: impl IntoIterator<Item = PathBuf>) -> Option<std::time::SystemTime> {
    outputs
        .into_iter()
        .flat_map(|output| {
            let own = std::fs::metadata(&output).and_then(|meta| meta.modified()).ok();
            let children = std::fs::read_dir(&output)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| entry.metadata().and_then(|meta| meta.modified()).ok());
            own.into_iter().chain(children).collect::<Vec<_>>()
        })
        .max()
}

/// The space free for this user on the disk that holds `path`. None where it can't be read.
// `fsblkcnt_t` is a u64 on Linux and a u32 on macOS.
#[allow(clippy::useless_conversion)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let stat = nix::sys::statvfs::statvfs(path).ok()?;
        Some(u64::from(stat.blocks_available()) * stat.fragment_size())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Sizes measured, each with when: a page that opens again shows them at once, and measures a folder again only
/// after `max_age`.
#[derive(Debug)]
pub struct SizeCache<T> {
    max_age: Duration,
    sizes: HashMap<PathBuf, (Instant, T)>,
}

impl<T: Clone> SizeCache<T> {
    pub fn new(max_age: Duration) -> Self {
        Self {
            max_age,
            sizes: HashMap::new(),
        }
    }

    /// The size measured for `path`, however old.
    pub fn get(&self, path: &Path) -> Option<T> {
        self.sizes.get(path).map(|(_, size)| size.clone())
    }

    /// Whether `path` should be measured again: never measured, or measured more than `max_age` before `now`.
    pub fn stale(&self, path: &Path, now: Instant) -> bool {
        self.sizes
            .get(path)
            .is_none_or(|(at, _)| now.saturating_duration_since(*at) > self.max_age)
    }

    pub fn put(&mut self, path: PathBuf, at: Instant, size: T) {
        self.sizes.insert(path, (at, size));
    }

    /// Forget `path`: it changed (its output was cleared, it was removed).
    pub fn forget(&mut self, path: &Path) {
        self.sizes.remove(path);
    }
}

#[cfg(test)]
#[path = "disk_tests.rs"]
mod tests;
