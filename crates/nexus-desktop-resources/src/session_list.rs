//! The Sessions tab's list (board S1), as plain functions: each row's state and words, the filters, find and the sort.

use std::collections::HashMap;

use nexus_resources::breakdown::Usage;
use nexus_workbench::idle_hold::Hold;

use crate::host::SessionRow;
use crate::session_rules::{below_in, children, held};

/// What a person can act on, from what the workbench knows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// A turn runs.
    Working,
    /// No turn, but the agent process is up and holds memory. The hold says why it stays, once known.
    Loaded(Option<Hold>),
    /// No process: only the worktree is left.
    #[default]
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
        Hold::Keeps {
            stops_in_ms: Some(ms), ..
        }
        | Hold::Idle { stops_in_ms: ms } => Some(stops_in(ms)),
        // Only a watched command leaves no time, and the arm above names it.
        Hold::Keeps { stops_in_ms: None, .. } => Some("keeps a watched command".into()),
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
    detail_with(row, crate::session_rules::below(&row.id, rows).len())
}

/// [`detail`] with its subsessions already counted.
pub fn detail_with(row: &SessionRow, subsessions: usize) -> String {
    let mut parts = vec![row.project.clone()];
    parts.extend(row.branch.clone());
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

/// Where the sampler is (board L3): no sample yet, sampling, or stopped by an error.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Measuring {
    #[default]
    Waiting,
    Live,
    Failed,
}

/// Whether a row's CPU and memory are known (board L1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reading {
    /// The numbers are real, a stopped row's 0 included.
    #[default]
    Known,
    /// A live row before the first sample: a placeholder.
    Waiting,
    /// This computer can't measure them: "–".
    Unknown,
}

/// One listed session with its numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub row: SessionRow,
    pub state: State,
    pub detail: String,
    /// The sessions below it, at any depth.
    pub subsessions: usize,
    /// Its use with its subsessions; zero when no process runs.
    pub usage: Usage,
    /// Whether `usage` is known yet.
    pub reading: Reading,
    /// Its worktree's size on disk, once measured.
    pub worktree: Option<u64>,
    /// It has a worktree whose size is still being measured.
    pub worktree_waiting: bool,
}

/// What the list draws from.
pub struct Inputs<'a> {
    pub rows: &'a [SessionRow],
    pub holds: &'a HashMap<String, Hold>,
    pub usage: &'a HashMap<String, Usage>,
    /// Each listed worktree's size by session id: None while it is measured.
    pub worktrees: &'a HashMap<String, Option<u64>>,
    /// The worktrees were listed: a session missing from them has none.
    pub disk_listed: bool,
    pub measuring: Measuring,
}

/// Every listed session, before the filter and find.
pub fn lines(inputs: &Inputs) -> Vec<Line> {
    let children = children(inputs.rows);
    held(inputs.rows)
        .map(|row| {
            let subsessions = below_in(&row.id, &children).len();
            let state = State::of(row, inputs.holds);
            let reading = match inputs.measuring {
                _ if !state.live() => Reading::Known,
                Measuring::Waiting => Reading::Waiting,
                Measuring::Live => Reading::Known,
                Measuring::Failed => Reading::Unknown,
            };
            let (worktree, worktree_waiting) = match inputs.worktrees.get(&row.id) {
                Some(size) => (*size, size.is_none()),
                None => (None, !inputs.disk_listed && row.branch.is_some()),
            };
            Line {
                row: row.clone(),
                state,
                detail: detail_with(row, subsessions),
                subsessions,
                usage: if state.live() {
                    inputs.usage.get(&row.id).copied().unwrap_or_default()
                } else {
                    Usage::default()
                },
                reading,
                worktree,
                worktree_waiting,
            }
        })
        .collect()
}

/// The sort the list uses: none (by state) until the first sample, and Worktree in place of Memory or CPU when this
/// computer can't measure them.
pub fn sort_in_use(picked: Sort, measuring: Measuring) -> Option<Sort> {
    match measuring {
        Measuring::Waiting => None,
        Measuring::Failed if matches!(picked, Sort::Memory | Sort::Cpu) => Some(Sort::Worktree),
        _ => Some(picked),
    }
}

/// The order before numbers exist: Working, Loaded, Stopped, Archived.
fn state_rank(state: State) -> u8 {
    match state {
        State::Working => 0,
        State::Loaded(_) => 1,
        State::Stopped => 2,
        State::Archived => 3,
    }
}

/// How many lines each filter keeps.
pub fn counts(lines: &[Line]) -> [usize; 4] {
    counts_of(lines.iter().map(|line| line.state))
}

/// How many of `states` each filter keeps, in one pass.
pub fn counts_of(states: impl Iterator<Item = State>) -> [usize; 4] {
    let mut counts = [0; 4];
    for state in states {
        for (ix, filter) in Filter::ALL.into_iter().enumerate() {
            counts[ix] += usize::from(filter.keeps(state));
        }
    }
    counts
}

impl AsRef<Line> for Line {
    fn as_ref(&self) -> &Line {
        self
    }
}

/// The lines `filter` keeps whose title, project or branch holds `find` (any case), in `sort` order. No sort orders
/// them by state, then by Last active. The lines may be shared (`Rc<Line>`), so sorting moves no line.
pub fn shown<L: AsRef<Line>>(mut lines: Vec<L>, filter: Filter, find: &str, sort: Option<Sort>) -> Vec<L> {
    let find = find.trim().to_lowercase();
    lines.retain(|line| {
        let line = line.as_ref();
        filter.keeps(line.state)
            && (find.is_empty()
                || [Some(&line.row.title), Some(&line.row.project), line.row.branch.as_ref()]
                    .into_iter()
                    .flatten()
                    .any(|text| text.to_lowercase().contains(&find)))
    });
    match sort {
        None => lines.sort_by_key(|line| {
            let line = line.as_ref();
            (state_rank(line.state), std::cmp::Reverse(line.row.updated_at))
        }),
        Some(Sort::Memory) => lines.sort_by_key(|line| std::cmp::Reverse(line.as_ref().usage.rss_mb)),
        Some(Sort::Cpu) => lines.sort_by(|a, b| b.as_ref().usage.cpu.total_cmp(&a.as_ref().usage.cpu)),
        Some(Sort::Worktree) => lines.sort_by_key(|line| std::cmp::Reverse(line.as_ref().worktree.unwrap_or(0))),
        Some(Sort::LastActive) => lines.sort_by_key(|line| std::cmp::Reverse(line.as_ref().row.updated_at)),
        Some(Sort::Name) => lines.sort_by_cached_key(|line| line.as_ref().row.title.to_lowercase()),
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
    /// Percent of all CPUs the listed sessions use, with their subsessions: the sum of the rows. None before a sample.
    pub cpu: Option<f32>,
    /// Percent of all CPUs busy on the whole computer, over the same samples.
    pub cpu_computer: f32,
    pub cores: u32,
}

impl Figures {
    pub fn memory_share(&self) -> f32 {
        if self.memory_total_mb == 0 {
            return 0.;
        }
        (self.memory_mb as f32 / self.memory_total_mb as f32 * 100.).min(100.)
    }

    /// The CPU meter's parts, 0 to 1: the sessions' share, then what else keeps the computer busy.
    pub fn cpu_meter(&self) -> [f32; 2] {
        let sessions = self.cpu.unwrap_or(0.).clamp(0., 100.);
        let rest = (self.cpu_computer.min(100.) - sessions).max(0.);
        [sessions / 100., rest / 100.]
    }

    /// The words beside the sessions' CPU: "of 16 cores · computer 54%".
    pub fn cpu_caption(&self) -> String {
        if self.cpu.is_none() || self.cores == 0 {
            return String::new();
        }
        format!("of {} cores · computer {}", self.cores, percent(self.cpu_computer))
    }
}

/// The figures from the session list and the lines' numbers. `computer` is the whole computer's CPU, None before a
/// sample.
pub fn figures(
    rows: &[SessionRow],
    lines: &[Line],
    memory_total_mb: u64,
    computer: Option<f32>,
    cores: u32,
) -> Figures {
    Figures {
        working: rows.iter().filter(|row| row.working).count(),
        loaded: rows.iter().filter(|row| row.working || row.live).count(),
        memory_mb: lines.iter().map(|line| u64::from(line.usage.rss_mb)).sum(),
        memory_total_mb,
        cpu: computer.map(|_| lines.iter().map(|line| line.usage.cpu).sum::<f32>() / cores.max(1) as f32),
        cpu_computer: computer.unwrap_or(0.),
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
