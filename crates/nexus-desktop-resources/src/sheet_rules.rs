//! The session sheet's rules (boards R1–R4), as plain functions: the metric switch, the numbers' words, which groups
//! open, the disk split, the sparkline's buckets, and moving to the next session.

use std::collections::HashSet;

use nexus_resources::breakdown::{Item, Metric, Part, Usage};

use nexus_resources::disk::WorktreeSize;

use crate::session_list::memory_words;

/// What the sheet measures: a process metric, or the worktree's disk space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SheetMetric {
    #[default]
    Memory,
    Cpu,
    DiskIo,
    DiskSpace,
}

impl SheetMetric {
    pub const ALL: [SheetMetric; 4] = [
        SheetMetric::Memory,
        SheetMetric::Cpu,
        SheetMetric::DiskIo,
        SheetMetric::DiskSpace,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SheetMetric::Memory => "Memory",
            SheetMetric::Cpu => "CPU",
            SheetMetric::DiskIo => "Disk I/O",
            SheetMetric::DiskSpace => "Disk space",
        }
    }

    /// The process metric it reads; None for disk space.
    pub fn process(self) -> Option<Metric> {
        match self {
            SheetMetric::Memory => Some(Metric::Memory),
            SheetMetric::Cpu => Some(Metric::Cpu),
            SheetMetric::DiskIo => Some(Metric::DiskIo),
            SheetMetric::DiskSpace => None,
        }
    }
}

/// A value by `metric` as the sheet writes it: "620 MB", "3.4 cores", "1.2 MB/s".
pub fn value_words(usage: &Usage, metric: Metric) -> String {
    match metric {
        Metric::Memory => memory_words(u64::from(usage.rss_mb)),
        Metric::Cpu => cores(usage.cpu),
        Metric::DiskIo => format!("{:.1} MB/s", usage.read_mb_s + usage.write_mb_s),
    }
}

/// A metric's number (as `Usage::value` reads it) in the sheet's words: a total that ticks over `UI_LONG` writes each
/// step with this.
pub fn number_words(value: f64, metric: Metric) -> String {
    let value = value.max(0.);
    match metric {
        Metric::Memory => memory_words(value.round() as u64),
        Metric::Cpu => cores(value as f32),
        Metric::DiskIo => format!("{value:.1} MB/s"),
    }
}

/// Percent of one core as cores: "3.4 cores", "1 core", "0 cores".
pub fn cores(cpu: f32) -> String {
    let cores = cpu / 100.;
    if cores <= 0.05 {
        "0 cores".into()
    } else if (cores - 1.).abs() < 0.05 {
        "1 core".into()
    } else {
        format!("{cores:.1} cores")
    }
}

/// The words beside the total: "resident memory", "of 16, last minute", "read and written".
pub fn total_caption(metric: SheetMetric, cpus: u32) -> String {
    match metric {
        SheetMetric::Memory => "resident memory".into(),
        SheetMetric::Cpu if cpus > 0 => format!("of {cpus}, now"),
        SheetMetric::Cpu => "now".into(),
        SheetMetric::DiskIo => "read and written".into(),
        SheetMetric::DiskSpace => "on disk".into(),
    }
}

/// The sheet's footnote for each metric.
pub fn foot(metric: SheetMetric, cpus: u32) -> String {
    match metric {
        SheetMetric::Memory => {
            "Read from this computer's process list every few seconds. Memory shared between processes \
                                counts once per process, so the sum can read a little high."
                .into()
        }
        SheetMetric::Cpu => format!(
            "A core is one CPU busy all the time: 2 cores means two of your {} are busy.",
            cpus.max(1)
        ),
        SheetMetric::DiskIo => "Reads and writes a second, split like Memory.".into(),
        SheetMetric::DiskSpace => "Clearing build output keeps the worktree, so the session opens at once; the next \
                                   build makes it again. Free disk removes the worktree and keeps the branch."
            .into(),
    }
}

/// Which groups show open: the person's choice once they toggled one, else `opens`, the largest by the metric
/// ([`nexus_resources::breakdown::Breakdown::opens`]).
pub fn open_parts(opens: Option<Part>, toggled: &HashSet<Part>) -> HashSet<Part> {
    let mut open: HashSet<Part> = opens.into_iter().collect();
    for part in toggled {
        if !open.remove(part) {
            open.insert(*part);
        }
    }
    open
}

/// A group's second words: the harness's name, the program a build runs, or how many items.
pub fn group_note(part: Part, items: &[Item]) -> String {
    match part {
        Part::Harness => items.first().map(|item| item.label.clone()).unwrap_or_default(),
        Part::Builds if items.len() == 1 => items[0].label.clone(),
        _ => items.len().to_string(),
    }
}

/// An item's second line: "pid 48211 · since 2h 14m", "rustc ×7, ld · 4 min", "Nexus helper".
pub fn item_note(item: &Item) -> String {
    if item.nexus {
        return "Nexus helper".into();
    }
    if item.session.is_some() {
        return format!("{} · subsession", processes(item.usage.procs));
    }
    let programs = item
        .programs
        .iter()
        .take(3)
        .map(|(name, n)| if *n > 1 { format!("{name} ×{n}") } else { name.clone() })
        .collect::<Vec<_>>()
        .join(", ");
    let since = format!("since {}", age(item.age_s));
    if programs.is_empty() || item.usage.procs <= 1 {
        format!("pid {} · {since}", item.pid)
    } else {
        format!("{programs} · {since}")
    }
}

fn processes(n: u32) -> String {
    if n == 1 {
        "1 process".into()
    } else {
        format!("{n} processes")
    }
}

/// "45s", "4 min", "2h 14m", "3d".
pub fn age(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{} min", seconds / 60),
        3600..86_400 => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
        _ => format!("{}d", seconds / 86_400),
    }
}

/// One part of the worktree on disk (board R3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskPart {
    pub label: &'static str,
    pub note: &'static str,
    pub bytes: u64,
}

/// The worktree split by kind, largest first, empty parts left out.
pub fn disk_parts(size: &WorktreeSize) -> Vec<DiskPart> {
    let mut parts = vec![
        DiskPart {
            label: "Build output",
            note: "remade by the next build",
            bytes: size.build,
        },
        DiskPart {
            label: "Dependencies",
            note: "installed again on the next install",
            bytes: size.dependencies,
        },
        DiskPart {
            label: "Source files",
            note: "the checkout",
            bytes: size.source,
        },
    ];
    parts.retain(|part| part.bytes > 0);
    parts.sort_by_key(|part| std::cmp::Reverse(part.bytes));
    parts
}

/// `values` in `buckets` columns, each the largest in its span, scaled 0 to 1 by the largest of all. Fewer values than
/// buckets keep one column each, at the right end, as the newest samples arrive.
pub fn spark(values: &[f64], buckets: usize) -> Vec<f32> {
    if values.is_empty() || buckets == 0 {
        return Vec::new();
    }
    let top = values.iter().copied().fold(0.0_f64, f64::max);
    let per = values.len().div_ceil(buckets).max(1);
    values
        .chunks(per)
        .map(|chunk| {
            let high = chunk.iter().copied().fold(0.0_f64, f64::max);
            if top > 0.0 { (high / top) as f32 } else { 0. }
        })
        .collect()
}

/// The session after (`step` 1) or before (-1) `id` in the shown order, stopping at the ends.
pub fn step(shown: &[String], id: &str, step: isize) -> Option<String> {
    let at = shown.iter().position(|shown| shown == id)? as isize;
    let next = at + step;
    (0..shown.len() as isize)
        .contains(&next)
        .then(|| shown[next as usize].clone())
}

/// The sheet's width as it opens the first time: it covers the list's number columns, so the names stay readable.
pub const SHEET_DEFAULT_W: f32 = 480.;
/// The narrowest sheet: the metric switch and a group's numbers still fit on one line.
pub const SHEET_MIN_W: f32 = 360.;
/// What the sheet leaves of the page at its widest: the session's name and its state.
const LIST_MIN_W: f32 = 320.;
/// One press of ← or → on the sheet's edge.
const SHEET_KEY_STEP: f32 = 16.;

/// The widest the sheet goes on a page `page` px wide: it leaves the list room for the names, and is never under the
/// narrowest.
pub fn sheet_max_width(page: f32) -> f32 {
    (page - LIST_MIN_W).floor().max(SHEET_MIN_W)
}

/// `width` held between the narrowest and the widest the page allows, in whole pixels. A width that is not a number
/// (a broken setting) is the default.
pub fn sheet_width(width: f32, page: f32) -> f32 {
    let width = if width.is_finite() { width } else { SHEET_DEFAULT_W };
    width.round().clamp(SHEET_MIN_W, sheet_max_width(page))
}

/// The width a drag gives: the sheet's left edge follows the pointer, its right edge stays on the page's.
pub fn sheet_width_at(pointer_x: f32, page_right: f32, page: f32) -> f32 {
    sheet_width(page_right - pointer_x, page)
}

/// The width ← or → gives with the edge focused: ← widens, as the edge moves left. None for other keys.
pub fn sheet_key_width(width: f32, page: f32, key: &str) -> Option<f32> {
    let step = match key {
        "left" => SHEET_KEY_STEP,
        "right" => -SHEET_KEY_STEP,
        _ => return None,
    };
    Some(sheet_width(width + step, page))
}

#[cfg(test)]
#[path = "sheet_rules_tests.rs"]
mod tests;
