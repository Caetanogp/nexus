//! The Disk tab's numbers (board D1), as plain functions over the measured worktrees: the breakdown bar, the three
//! "Safe to free now" suggestions, what stays and why. Whether a worktree can go is `cleanup::can_go`, the rules a
//! sweep and Remove use; nothing here decides that again.

use std::time::Instant;

use gpui_kit::SharedString;
use nexus_desktop_ui::format::{ago_words, disk_size};
use nexus_resources::disk::WorktreeSize;
use nexus_workbench::cleanup::{CanGo, Listed};

use crate::status::{LoadStatus, StatusAction, TabCount};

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
    /// Rows not yet measured or checked. Free waits until none are left: a suggestion could still grow or shrink.
    pub pending: usize,
}

impl SafeToFree {
    pub fn bytes(&self) -> u64 {
        self.idle_output.bytes + self.archived.bytes + self.orphans.bytes
    }

    pub fn is_empty(&self) -> bool {
        self.idle_output.is_empty() && self.archived.is_empty() && self.orphans.is_empty()
    }

    /// Every row is measured and checked: Free and each suggestion's button work.
    pub fn ready(&self) -> bool {
        self.pending == 0
    }

    /// The line under the suggestions while rows are checked (board DL1).
    pub fn pending_line(&self) -> Option<String> {
        (self.pending > 0).then(|| {
            let what = if self.pending == 1 { "worktree" } else { "worktrees" };
            format!(
                "Checking {} more {what}. Free waits until every check ends.",
                self.pending
            )
        })
    }
}

/// "1 worktree", "3 worktrees".
pub fn worktrees(count: usize) -> String {
    if count == 1 {
        "1 worktree".into()
    } else {
        format!("{count} worktrees")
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
        if row.size.is_none() || row.can_go.is_none() {
            safe.pending += 1;
        }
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
    LastActive,
    Name,
}

impl DiskSort {
    pub const ALL: [DiskSort; 4] = [
        DiskSort::Size,
        DiskSort::BuildOutput,
        DiskSort::LastActive,
        DiskSort::Name,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DiskSort::Size => "Size",
            DiskSort::BuildOutput => "Build output",
            DiskSort::LastActive => "Last active",
            DiskSort::Name => "Name",
        }
    }
}

/// How two rows compare in `sort`'s order: the largest (or newest) first, a row with no number last in name order.
fn compare(a: &WorktreeRow, b: &WorktreeRow, sort: DiskSort) -> std::cmp::Ordering {
    let key = |row: &WorktreeRow| -> Option<i64> {
        if sort == DiskSort::LastActive {
            return row.listed.updated_at;
        }
        let size = row.size.as_ref()?;
        let bytes = match sort {
            DiskSort::BuildOutput => size.output_total(),
            _ => size.total(),
        };
        Some(i64::try_from(bytes).unwrap_or(i64::MAX))
    };
    match sort {
        DiskSort::Name => name(a).cmp(&name(b)),
        _ => key(b).cmp(&key(a)).then_with(|| name(a).cmp(&name(b))),
    }
}

/// The Disk list's filter (board T1 of the toolbar design): what can go, what stays, worktrees with no session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiskFilter {
    #[default]
    All,
    /// Removing loses nothing: merged, pushed or already gone.
    CanGo,
    /// In use, uncommitted or unpushed.
    Kept,
    /// No session's: an orphan.
    NoSession,
}

impl DiskFilter {
    pub const ALL: [DiskFilter; 4] = [
        DiskFilter::All,
        DiskFilter::CanGo,
        DiskFilter::Kept,
        DiskFilter::NoSession,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DiskFilter::All => "All",
            DiskFilter::CanGo => "Can go",
            DiskFilter::Kept => "Kept",
            DiskFilter::NoSession => "No session",
        }
    }

    /// A row still being checked is kept only by All: whether it can go is not known yet.
    pub fn keeps(self, row: &WorktreeRow) -> bool {
        match self {
            DiskFilter::All => true,
            DiskFilter::CanGo => row.can_go.is_some_and(CanGo::can_go),
            DiskFilter::Kept => row.can_go.is_some_and(|can_go| !can_go.can_go()),
            DiskFilter::NoSession => row.listed.thread_id.is_none(),
        }
    }
}

/// How many rows each filter keeps, over every row: the find text does not change them, as on the Sessions tab.
pub fn filter_counts<'a>(rows: impl IntoIterator<Item = &'a WorktreeRow>) -> [usize; 4] {
    let mut counts = [0; 4];
    for row in rows {
        for (ix, filter) in DiskFilter::ALL.into_iter().enumerate() {
            counts[ix] += usize::from(filter.keeps(row));
        }
    }
    counts
}

/// The row holds `find` (already trimmed and lowercased) in its name, branch, folder or session title. Empty matches.
pub fn matches(row: &WorktreeRow, session_title: Option<&str>, find: &str) -> bool {
    if find.is_empty() {
        return true;
    }
    let name = name(row);
    [
        Some(name.as_str()),
        row.listed.branch.as_deref(),
        Some(row.listed.path.as_str()),
        session_title,
        row.listed.title.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(|text| text.to_lowercase().contains(find))
}

/// The rows in `sort`'s order: the largest first, a row still measuring last.
pub fn sort_rows(rows: &mut [WorktreeRow], sort: DiskSort) {
    rows.sort_by(|a, b| compare(a, b, sort));
}

/// The indexes of `rows` in `sort`'s order. The Disk tab takes it once when a scan starts and keeps it while rows are
/// measured, so a row that gets its size does not jump under the cursor; it sorts again when the scan ends.
pub fn order(rows: &[WorktreeRow], sort: DiskSort) -> Vec<usize> {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|a, b| compare(&rows[*a], &rows[*b], sort));
    order
}

/// Where a disk scan is (boards DL0–DL2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanPhase {
    /// Asking the app for the worktrees.
    Listing,
    /// Measuring the rows, then Nexus's folders.
    Measuring,
    /// Every row and folder is measured.
    Finished(Instant),
    /// The worktrees could not be listed.
    Failed,
}

/// How far a scan got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanProgress {
    /// The worktrees were listed at least once: rows are on the page.
    pub listed_once: bool,
    pub phase: ScanPhase,
    /// Rows listed.
    pub listed: usize,
    /// Rows measured by this scan, or fresh from the cache.
    pub measured: usize,
    /// Rows whose "Can it go?" is known.
    pub checked: usize,
    /// Rows with a size to show, old or new.
    pub sized: usize,
    /// Every row's size came from a fresh cache when the scan started.
    pub fresh: bool,
}

impl ScanProgress {
    pub fn finished_at(&self) -> Option<Instant> {
        match self.phase {
            ScanPhase::Finished(at) => Some(at),
            _ => None,
        }
    }

    /// The share of rows measured, 0 to 1.
    pub fn share(&self) -> f32 {
        if self.listed == 0 {
            1.
        } else {
            self.measured as f32 / self.listed as f32
        }
    }
}

/// The Disk tab's count: the total once it stops growing, a ring while it does, nothing before the list.
pub fn tab_count(progress: &ScanProgress, total: u64) -> TabCount {
    let text = || TabCount::Text(disk_size(total).into());
    if !progress.listed_once {
        return TabCount::Hidden;
    }
    match progress.phase {
        ScanPhase::Listing => TabCount::Progress(None),
        ScanPhase::Measuring if !progress.fresh => TabCount::Progress(Some(progress.share())),
        _ => text(),
    }
}

/// The Disk tab's status at the tab row's right end. `now` reads the "ago".
pub fn load_status(progress: &ScanProgress, now: Instant) -> LoadStatus {
    let again = |label: &str| Some((SharedString::from(label.to_string()), StatusAction::MeasureDiskAgain));
    let working = |text: String, progress: Option<f32>| LoadStatus::Working {
        text: text.into(),
        progress,
    };
    let p = progress;
    match p.phase {
        ScanPhase::Failed => LoadStatus::Problem {
            text: "Couldn't list worktrees".into(),
            action: again("Try again"),
        },
        ScanPhase::Listing => working("Listing worktrees…".into(), None),
        ScanPhase::Finished(at) => LoadStatus::Done {
            text: format!("Measured {}", ago_words(now.saturating_duration_since(at))).into(),
            action: again("Measure again"),
        },
        ScanPhase::Measuring if p.measured < p.listed && p.sized == p.listed => working(
            format!("Updating {}…", worktrees(p.listed - p.measured)),
            Some(p.share()),
        ),
        ScanPhase::Measuring if p.measured < p.listed => working(
            format!("Measuring {} of {} worktrees…", p.measured, p.listed),
            Some(p.share()),
        ),
        ScanPhase::Measuring if p.checked < p.listed => {
            working(format!("Checking {}…", worktrees(p.listed - p.checked)), None)
        }
        ScanPhase::Measuring => working("Measuring app folders…".into(), None),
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
