use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nexus_workbench::git::editor::{Baseline, Commit};
use similar::{Algorithm, DiffTag, capture_diff_slices_deadline};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    Added,
    Modified,
    Deleted,
}

impl Change {
    pub(super) fn letter(self) -> char {
        match self {
            Self::Added => 'A',
            Self::Modified => 'M',
            Self::Deleted => 'D',
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Blame {
    Uncommitted,
    Committed(Arc<Commit>),
    Unavailable,
}

pub(super) struct Snapshot {
    pub(super) marks: Vec<(Range<usize>, Change)>,
    pub(super) blame: Vec<Blame>,
}

impl Snapshot {
    pub(super) fn compare(baseline: &Baseline, text: &str) -> Self {
        let old: Vec<_> = baseline.text.split_inclusive('\n').map(diff_line).collect();
        let mut offsets = Vec::new();
        let mut offset = 0;
        let new: Vec<_> = text
            .split_inclusive('\n')
            .map(|line| {
                offsets.push(offset);
                offset += line.len();
                diff_line(line)
            })
            .collect();
        offsets.push(text.len());

        let mut marks = Vec::new();
        let mut blame = Vec::with_capacity(new.len());
        let deadline = Instant::now() + Duration::from_millis(100);
        for op in capture_diff_slices_deadline(Algorithm::Myers, &old, &new, Some(deadline)) {
            let before = op.old_range();
            let after = op.new_range();
            if op.tag() == DiffTag::Equal {
                blame.extend(baseline.commits[before].iter().map(|commit| {
                    commit
                        .as_ref()
                        .map_or(Blame::Unavailable, |commit| Blame::Committed(commit.clone()))
                }));
                continue;
            }
            // A replacement can contain additional inserted lines or a remainder of removed lines.
            let modified = before.len().min(after.len());
            let split = after.start + modified;
            if modified > 0 {
                marks.push((offsets[after.start]..offsets[split], Change::Modified));
            }
            if split < after.end {
                marks.push((offsets[split]..offsets[after.end], Change::Added));
            }
            if before.len() > modified {
                marks.push((offsets[after.end]..offsets[after.end], Change::Deleted));
            }
            blame.extend((0..after.len()).map(|_| Blame::Uncommitted));
        }
        Self { marks, blame }
    }
}

/// Normalize CRLF for comparison while preserving the presence of the final newline.
fn diff_line(line: &str) -> (&str, bool) {
    match line.strip_suffix('\n') {
        Some(line) => (line.strip_suffix('\r').unwrap_or(line), true),
        None => (line, false),
    }
}

#[cfg(test)]
#[path = "diff_tests.rs"]
mod tests;
