//! The Disk tab's numbers (board D1), as plain functions over the measured worktrees: the breakdown bar, the three
//! "Safe to free now" suggestions, what stays and why. Whether a worktree can go is `cleanup::can_go`, the rules a
//! sweep and Remove use; nothing here decides that again.

use nexus_resources::disk::WorktreeSize;
use nexus_workbench::cleanup::{CanGo, Listed};

/// Build output untouched this long is safe to clear.
pub const IDLE_OUTPUT_DAYS: u32 = 2;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// One worktree as the Disk tab lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct WorktreeRow {
    pub listed: Listed,
    /// None: "Measuring…".
    pub size: Option<WorktreeSize>,
    /// None while git is asked.
    pub can_go: Option<CanGo>,
    /// When its build output was last written (ms since the epoch); None with no output.
    pub output_changed: Option<i64>,
    /// It is in the reviews folder: a review copy.
    pub review: bool,
}

impl WorktreeRow {
    pub fn removable(&self) -> bool {
        self.can_go.is_some_and(CanGo::can_go)
    }

    /// Its build output sat untouched for [`IDLE_OUTPUT_DAYS`] and no agent runs in it.
    pub fn output_idle(&self, now: i64) -> bool {
        !self.listed.live
            && self.size.as_ref().is_some_and(|size| size.output_total() > 0)
            && self
                .output_changed
                .is_some_and(|at| now - at >= i64::from(IDLE_OUTPUT_DAYS) * DAY_MS)
    }
}

/// The sizes of Nexus's own folders, apart from the worktrees. None until measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Folders {
    /// The sessions' store, attachments and logs.
    pub data: Option<u64>,
    /// The web engine's profile and other caches.
    pub cache: Option<u64>,
    /// Free on the disk that holds the worktrees.
    pub free: Option<u64>,
}

/// The breakdown bar's five parts, in bytes, in the order the legend reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Breakdown {
    pub worktrees: u64,
    pub build_output: u64,
    pub reviews: u64,
    pub data: u64,
    pub cache: u64,
}

impl Breakdown {
    pub fn total(&self) -> u64 {
        self.worktrees + self.build_output + self.reviews + self.data + self.cache
    }

    pub fn parts(&self) -> [(&'static str, u64); 5] {
        [
            ("Worktrees", self.worktrees),
            ("Build output in worktrees", self.build_output),
            ("Review copies", self.reviews),
            ("Transcripts and logs", self.data),
            ("App cache", self.cache),
        ]
    }
}

/// The bar from what is measured so far: a row still measuring adds nothing yet.
pub fn breakdown(rows: &[WorktreeRow], folders: &Folders) -> Breakdown {
    let mut out = Breakdown {
        data: folders.data.unwrap_or(0),
        cache: folders.cache.unwrap_or(0),
        ..Breakdown::default()
    };
    for row in rows {
        let Some(size) = &row.size else { continue };
        if row.review {
            out.reviews += size.total();
        } else {
            out.worktrees += size.source;
            out.build_output += size.output_total();
        }
    }
    out
}

/// What one suggestion frees.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Suggestion {
    /// The worktrees it acts on, by path.
    pub paths: Vec<String>,
    pub bytes: u64,
}

impl Suggestion {
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    fn add(&mut self, row: &WorktreeRow, bytes: u64) {
        self.paths.push(row.listed.path.clone());
        self.bytes += bytes;
    }
}

/// "Safe to free now": clear idle build output, remove archived sessions' worktrees, remove worktrees with no session.
/// A worktree that goes is not also cleared, so nothing counts twice.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SafeToFree {
    pub idle_output: Suggestion,
    pub archived: Suggestion,
    pub orphans: Suggestion,
    /// What a rule matched but stays: uncommitted, unpushed, in use.
    pub kept: Kept,
}

impl SafeToFree {
    pub fn bytes(&self) -> u64 {
        self.idle_output.bytes + self.archived.bytes + self.orphans.bytes
    }

    pub fn is_empty(&self) -> bool {
        self.idle_output.is_empty() && self.archived.is_empty() && self.orphans.is_empty()
    }
}

/// Worktrees an archived or orphan suggestion would have taken, by why they stay.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    pub uncommitted: usize,
    pub unpushed: usize,
    pub in_use: usize,
}

impl Kept {
    /// "Kept: 3 with uncommitted changes, 1 with unpushed commits, 4 in use"; None when none stay.
    pub fn line(&self) -> Option<String> {
        let parts: Vec<String> = [
            (self.uncommitted, "with uncommitted changes"),
            (self.unpushed, "with unpushed commits"),
            (self.in_use, "in use"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| format!("{count} {what}"))
        .collect();
        (!parts.is_empty()).then(|| format!("Kept: {}", parts.join(", ")))
    }
}

pub fn safe_to_free(rows: &[WorktreeRow], now: i64) -> SafeToFree {
    let mut safe = SafeToFree::default();
    for row in rows {
        let Some(size) = &row.size else { continue };
        let candidate = row.listed.archived || row.listed.thread_id.is_none();
        if candidate && row.removable() {
            if row.listed.thread_id.is_none() {
                safe.orphans.add(row, size.total());
            } else {
                safe.archived.add(row, size.total());
            }
            continue;
        }
        if candidate {
            match row.can_go {
                Some(CanGo::Uncommitted { .. }) => safe.kept.uncommitted += 1,
                Some(CanGo::Unpushed { .. }) => safe.kept.unpushed += 1,
                Some(CanGo::InUse) => safe.kept.in_use += 1,
                _ => {}
            }
        }
        if row.output_idle(now) {
            safe.idle_output.add(row, size.output_total());
        }
    }
    safe
}

/// How the worktree list sorts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiskSort {
    #[default]
    Size,
    BuildOutput,
    Name,
}

impl DiskSort {
    pub const ALL: [DiskSort; 3] = [DiskSort::Size, DiskSort::BuildOutput, DiskSort::Name];

    pub fn label(self) -> &'static str {
        match self {
            DiskSort::Size => "Size",
            DiskSort::BuildOutput => "Build output",
            DiskSort::Name => "Name",
        }
    }
}

/// The rows in `sort`'s order: the largest first, a row still measuring last.
pub fn sort_rows(rows: &mut [WorktreeRow], sort: DiskSort) {
    let key = |row: &WorktreeRow| -> Option<u64> {
        let size = row.size.as_ref()?;
        Some(match sort {
            DiskSort::BuildOutput => size.output_total(),
            _ => size.total(),
        })
    };
    match sort {
        DiskSort::Name => rows.sort_by_cached_key(name),
        _ => rows.sort_by(|a, b| key(b).cmp(&key(a)).then(name(a).cmp(&name(b)))),
    }
}

/// A row's name: its branch, else its folder's name.
pub fn name(row: &WorktreeRow) -> String {
    row.listed.branch.clone().unwrap_or_else(|| {
        std::path::Path::new(&row.listed.path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| row.listed.path.clone())
    })
}

#[cfg(test)]
#[path = "disk_rules_tests.rs"]
mod tests;
