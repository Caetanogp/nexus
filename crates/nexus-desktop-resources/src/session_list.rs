//! The Sessions tab's list (board S1), as plain functions: each row's state and words, the filters, find and the sort.

use std::collections::HashMap;

use nexus_resources::breakdown::Usage;
use nexus_workbench::idle_hold::Hold;

use crate::host::SessionRow;
use crate::session_rules::{below, held};

/// What a person can act on, from what the workbench knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// A turn runs.
    Working,
    /// No turn, but the agent process is up and holds memory. The hold says why it stays, once known.
    Loaded(Option<Hold>),
    /// No process: only the worktree is left.
    Stopped,
    Archived,
}

impl State {
    pub fn of(row: &SessionRow, holds: &HashMap<String, Hold>) -> Self {
        if row.working {
            State::Working
        } else if row.live {
            State::Loaded(holds.get(&row.id).copied())
        } else if row.archived {
            State::Archived
        } else {
            State::Stopped
        }
    }

    /// Its agent runs: Stop applies.
    pub fn live(self) -> bool {
        matches!(self, State::Working | State::Loaded(_))
    }

    /// The State column's words: "Working", "Loaded · keeps 1 command", "Loaded · stops in 18 min", "Stopped".
    pub fn label(self) -> String {
        match self {
            State::Working => "Working".into(),
            State::Loaded(hold) => match hold.and_then(hold_words) {
                Some(why) => format!("Loaded · {why}"),
                None => "Loaded".into(),
            },
            State::Stopped => "Stopped".into(),
            State::Archived => "Archived".into(),
        }
    }
}

/// Why a loaded session stays, in a few words. None for a hold that says it works.
pub fn hold_words(hold: Hold) -> Option<String> {
    match hold {
        Hold::Working => None,
        Hold::Waking => Some("waits for a wake-up".into()),
        Hold::Keeps { commands, .. } if commands > 0 => Some(format!("keeps {}", count(commands, "command"))),
        Hold::Keeps { crew: true, .. } => Some("keeps its crew".into()),
        Hold::Keeps { watched: true, .. } => Some("keeps a watched command".into()),
        Hold::Keeps { stops_in_ms, .. } | Hold::Idle { stops_in_ms } => Some(stops_in(stops_in_ms)),
    }
}

/// "stops in 18 min", "stops in 2 h", "stops now".
pub fn stops_in(ms: u64) -> String {
    let minutes = ms.div_ceil(60_000);
    match minutes {
        0 => "stops now".into(),
        1..=90 => format!("stops in {minutes} min"),
        _ => format!("stops in {} h", minutes.div_ceil(60)),
    }
}

/// "1 command", "2 commands".
pub fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// The row's second line: "Nexus · nexus/k3f9 · 2 subsessions".
pub fn detail(row: &SessionRow, rows: &[SessionRow]) -> String {
    let mut parts = vec![row.project.clone()];
    parts.extend(row.branch.clone());
    let subsessions = below(&row.id, rows).len();
    if subsessions > 0 {
        parts.push(count(subsessions, "subsession"));
    } else if row.background > 0 {
        parts.push(count(row.background, "background command"));
    }
    if row.archived {
        parts.push("archived".into());
    }
    parts.retain(|part| !part.is_empty());
    parts.join(" · ")
}

/// What Stop ends, under it in the ⋯ menu (board S2): "Ends the agent, 2 subsessions and 1 background command. Frees
/// 1.6 GB. It resumes on your next message."
pub fn stop_words(subsessions: usize, background: usize, memory_mb: u64) -> String {
    let mut ends = vec!["the agent".to_string()];
    if subsessions > 0 {
        ends.push(count(subsessions, "subsession"));
    }
    if background > 0 {
        ends.push(count(background, "background command"));
    }
    let last = ends.pop().unwrap_or_default();
    let ends = if ends.is_empty() {
        last
    } else {
        format!("{} and {last}", ends.join(", "))
    };
    let frees = if memory_mb > 0 {
        format!(
            " Frees {}.",
            nexus_desktop_ui::format::disk_size(memory_mb * 1024 * 1024)
        )
    } else {
        String::new()
    };
    format!("Ends {ends}.{frees} It resumes on your next message.")
}

/// The segmented filter above the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Working,
    Loaded,
    /// Stopped and archived: no process.
    Stopped,
}

impl Filter {
    pub const ALL: [Filter; 4] = [Filter::All, Filter::Working, Filter::Loaded, Filter::Stopped];

    pub fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Working => "Working",
            Filter::Loaded => "Loaded",
            Filter::Stopped => "Stopped",
        }
    }

    pub fn keeps(self, state: State) -> bool {
        match self {
            Filter::All => true,
            Filter::Working => state == State::Working,
            Filter::Loaded => matches!(state, State::Loaded(_)),
            Filter::Stopped => matches!(state, State::Stopped | State::Archived),
        }
    }
}

/// The list's order. Numbers sort largest first; Last active, latest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Memory,
    Cpu,
    Worktree,
    LastActive,
    Name,
}

impl Sort {
    pub const ALL: [Sort; 5] = [Sort::Memory, Sort::Cpu, Sort::Worktree, Sort::LastActive, Sort::Name];

    pub fn label(self) -> &'static str {
        match self {
            Sort::Memory => "Memory",
            Sort::Cpu => "CPU",
            Sort::Worktree => "Worktree",
            Sort::LastActive => "Last active",
            Sort::Name => "Name",
        }
    }
}

/// One listed session with its numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub row: SessionRow,
    pub state: State,
    pub detail: String,
    /// Its use with its subsessions; zero when no process runs.
    pub usage: Usage,
    /// Its worktree's size on disk, once measured.
    pub worktree: Option<u64>,
}

/// What the list draws from.
pub struct Inputs<'a> {
    pub rows: &'a [SessionRow],
    pub holds: &'a HashMap<String, Hold>,
    pub usage: &'a HashMap<String, Usage>,
    /// Worktree sizes by session id.
    pub worktrees: &'a HashMap<String, u64>,
}

/// Every listed session, before the filter and find.
pub fn lines(inputs: &Inputs) -> Vec<Line> {
    held(inputs.rows)
        .map(|row| {
            let state = State::of(row, inputs.holds);
            Line {
                row: row.clone(),
                state,
                detail: detail(row, inputs.rows),
                usage: if state.live() {
                    inputs.usage.get(&row.id).copied().unwrap_or_default()
                } else {
                    Usage::default()
                },
                worktree: inputs.worktrees.get(&row.id).copied(),
            }
        })
        .collect()
}

/// How many lines each filter keeps.
pub fn counts(lines: &[Line]) -> [usize; 4] {
    Filter::ALL.map(|filter| lines.iter().filter(|line| filter.keeps(line.state)).count())
}

/// The lines `filter` keeps whose title, project or branch holds `find` (any case), in `sort` order.
pub fn shown(mut lines: Vec<Line>, filter: Filter, find: &str, sort: Sort) -> Vec<Line> {
    let find = find.trim().to_lowercase();
    lines.retain(|line| {
        filter.keeps(line.state)
            && (find.is_empty()
                || [Some(&line.row.title), Some(&line.row.project), line.row.branch.as_ref()]
                    .into_iter()
                    .flatten()
                    .any(|text| text.to_lowercase().contains(&find)))
    });
    match sort {
        Sort::Memory => lines.sort_by_key(|line| std::cmp::Reverse(line.usage.rss_mb)),
        Sort::Cpu => lines.sort_by(|a, b| b.usage.cpu.total_cmp(&a.usage.cpu)),
        Sort::Worktree => lines.sort_by_key(|line| std::cmp::Reverse(line.worktree.unwrap_or(0))),
        Sort::LastActive => lines.sort_by_key(|line| std::cmp::Reverse(line.row.updated_at)),
        Sort::Name => lines.sort_by_cached_key(|line| line.row.title.to_lowercase()),
    }
    lines
}

/// The figures above the list (board S1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Figures {
    /// Sessions with a turn running, subsessions included.
    pub working: usize,
    /// Sessions whose agent runs, subsessions included.
    pub loaded: usize,
    /// Memory the listed sessions use, with their subsessions (MB).
    pub memory_mb: u64,
    pub memory_total_mb: u64,
    /// Percent of all CPUs busy over the last minute.
    pub cpu: Option<f32>,
    pub cores: u32,
}

impl Figures {
    pub fn memory_share(&self) -> f32 {
        if self.memory_total_mb == 0 {
            return 0.;
        }
        (self.memory_mb as f32 / self.memory_total_mb as f32 * 100.).min(100.)
    }
}

/// The figures from the session list and the lines' numbers.
pub fn figures(rows: &[SessionRow], lines: &[Line], memory_total_mb: u64, cpu: Option<f32>, cores: u32) -> Figures {
    Figures {
        working: rows.iter().filter(|row| row.working).count(),
        loaded: rows.iter().filter(|row| row.working || row.live).count(),
        memory_mb: lines.iter().map(|line| u64::from(line.usage.rss_mb)).sum(),
        memory_total_mb,
        cpu,
        cores,
    }
}

/// A number of megabytes as the page shows it: "2.1 GB", "940 MB", "0".
pub fn memory_words(mb: u64) -> String {
    if mb == 0 {
        "0".into()
    } else {
        nexus_desktop_ui::format::disk_size(mb * 1024 * 1024)
    }
}

/// A whole percent: "38%", and "0%" for nothing.
pub fn percent(value: f32) -> String {
    format!("{}%", value.max(0.).round() as u64)
}

#[cfg(test)]
#[path = "session_list_tests.rs"]
mod tests;
