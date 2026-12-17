//! One session's use, split by what holds it: the Resources page's session sheet. Plain functions over a sample's
//! processes ([`ProcSample`]), so the rules run in tests without a process table.
//!
//! A session's processes carry its `NEXUS_SESSION_ID` ([`crate::classify`]). They split into five parts:
//!
//! - **Harness**: the agent itself (Claude Code, Codex, ...).
//! - **MCP servers**: what the harness started straight, not through a shell. Nexus's own (`--mcp`, `--browser-mcp`)
//!   are tagged.
//! - **Subsessions**: every process of a session below this one, rolled up, one item per direct child. A subsession
//!   has a session id of its own, so the rollup needs the parent of each session (`parents`).
//! - **Commands** and **Builds**: what a shell runs, from the agent or from the Terminal tab. A command whose processes
//!   include a build tool (cargo, rustc, a linker) is a build.
//!
//! An item is one tree: its first process below the harness (or below the app, for a terminal's command) and all it
//! started. Stopping an item ends that tree.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::model::{ProcSample, Role};

/// One of the five parts of a session's use, in the order the sheet names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Part {
    Harness,
    Mcp,
    Subsessions,
    Commands,
    Builds,
}

impl Part {
    pub const ALL: [Part; 5] = [
        Part::Harness,
        Part::Mcp,
        Part::Subsessions,
        Part::Commands,
        Part::Builds,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Part::Harness => "Harness",
            Part::Mcp => "MCP servers",
            Part::Subsessions => "Subsessions",
            Part::Commands => "Commands",
            Part::Builds => "Builds",
        }
    }
}

/// What the sheet measures. Disk space is not a process's: the disk scan gives it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Metric {
    #[default]
    Memory,
    Cpu,
    DiskIo,
}

/// A sum of processes' use.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub procs: u32,
    /// Percent of one core: 200 is two cores busy.
    pub cpu: f32,
    pub rss_mb: u32,
    pub read_mb_s: f32,
    pub write_mb_s: f32,
}

impl Usage {
    pub fn of(process: &ProcSample) -> Self {
        Self {
            procs: 1,
            cpu: process.cpu,
            rss_mb: process.rss_mb,
            read_mb_s: process.read_mb_s,
            write_mb_s: process.write_mb_s,
        }
    }

    pub fn add(&mut self, other: &Usage) {
        self.procs += other.procs;
        self.cpu += other.cpu;
        self.rss_mb += other.rss_mb;
        self.read_mb_s += other.read_mb_s;
        self.write_mb_s += other.write_mb_s;
    }

    /// The number a metric reads: MiB, percent of a core, or MB a second read and written.
    pub fn value(&self, metric: Metric) -> f64 {
        match metric {
            Metric::Memory => f64::from(self.rss_mb),
            Metric::Cpu => f64::from(self.cpu),
            Metric::DiskIo => f64::from(self.read_mb_s + self.write_mb_s),
        }
    }
}

/// One tree of processes, or one subsession rolled up.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// What it reads as: the command, the server or the program.
    pub label: String,
    /// The tree's first process: what Stop ends, with all below it. For a subsession, its harness's.
    pub pid: u32,
    /// A subsession's own id; None for a process tree.
    pub session: Option<String>,
    /// One of Nexus's own helpers.
    pub nexus: bool,
    /// The programs in the tree with how many of each, most first: `rustc ×7, ld`.
    pub programs: Vec<(String, u32)>,
    /// How long its first process has run, in seconds.
    pub age_s: u64,
    pub usage: Usage,
}

/// One part of a session, with its items.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub part: Part,
    pub usage: Usage,
    pub items: Vec<Item>,
}

/// A session's use, split into parts. A part with nothing in it is left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Breakdown {
    pub session: String,
    pub total: Usage,
    pub groups: Vec<Group>,
}

/// Shells: a tree that starts with one is a command, not a server.
const SHELLS: &[&str] = &["sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "nu"];

fn is_shell(process: &ProcSample) -> bool {
    SHELLS.contains(&process.name.as_str())
}

/// Every session below `session`, from each session's parent (child → parent). A loop in the map stops the walk.
pub fn descendants(session: &str, parents: &HashMap<String, String>) -> HashSet<String> {
    let mut below = HashSet::new();
    let mut frontier = vec![session.to_string()];
    while let Some(at) = frontier.pop() {
        for (child, parent) in parents {
            if *parent == at && child != session && below.insert(child.clone()) {
                frontier.push(child.clone());
            }
        }
    }
    below
}

/// Each session's own use and the use of every session below it, by session id: the list's numbers. A session with no
/// process is absent.
pub fn rolled_up(procs: &[ProcSample], parents: &HashMap<String, String>) -> HashMap<String, Usage> {
    let mut own: HashMap<String, Usage> = HashMap::new();
    for process in procs {
        if let Some(session) = &process.session {
            own.entry(session.clone()).or_default().add(&Usage::of(process));
        }
    }
    let mut rolled = own.clone();
    for (session, usage) in &own {
        // Up the parent chain, each ancestor once.
        let mut seen = HashSet::from([session.clone()]);
        let mut at = parents.get(session);
        while let Some(parent) = at {
            if !seen.insert(parent.clone()) {
                break;
            }
            rolled.entry(parent.clone()).or_default().add(usage);
            at = parents.get(parent);
        }
    }
    rolled
}

impl Breakdown {
    /// `session`'s use among `procs`, its subsessions rolled up by `parents` (child → parent).
    pub fn of(session: &str, procs: &[ProcSample], parents: &HashMap<String, String>) -> Self {
        // A tree's walk up and its harness check only follow this session's processes, so only they are indexed.
        let by_pid: HashMap<u32, &ProcSample> = procs
            .iter()
            .filter(|process| process.session.as_deref() == Some(session))
            .map(|process| (process.pid, process))
            .collect();
        let below = descendants(session, parents);
        let mut parts: BTreeMap<Part, Vec<Item>> = BTreeMap::new();

        // Subsessions: one item per direct child, holding the child and everything below it.
        let mut children: BTreeMap<String, Item> = BTreeMap::new();
        for process in procs {
            let Some(owner) = process.session.as_deref().filter(|owner| below.contains(*owner)) else {
                continue;
            };
            let Some(child) = direct_child(owner, session, parents) else {
                continue;
            };
            let item = children.entry(child.clone()).or_insert_with(|| Item {
                label: child.clone(),
                pid: 0,
                session: Some(child.clone()),
                nexus: false,
                programs: Vec::new(),
                age_s: 0,
                usage: Usage::default(),
            });
            item.usage.add(&Usage::of(process));
            if owner == child && process.role == Role::Harness && (item.pid == 0 || process.pid < item.pid) {
                item.pid = process.pid;
                item.age_s = process.age_s;
            }
        }
        if !children.is_empty() {
            parts.insert(Part::Subsessions, children.into_values().collect());
        }

        // This session's own processes, as trees under their first process.
        let own: Vec<&ProcSample> = procs
            .iter()
            .filter(|process| process.session.as_deref() == Some(session))
            .collect();
        let mut trees: BTreeMap<u32, Vec<&ProcSample>> = BTreeMap::new();
        for process in &own {
            if process.role == Role::Harness {
                parts
                    .entry(Part::Harness)
                    .or_default()
                    .push(item_of(process, &[process], false));
                continue;
            }
            trees.entry(root(process, session, &by_pid)).or_default().push(process);
        }
        for (root_pid, tree) in trees {
            let Some(first) = by_pid.get(&root_pid) else {
                continue;
            };
            let nexus = tree.iter().any(|process| process.role == Role::NexusMcp);
            let under_harness = by_pid
                .get(&first.ppid)
                .is_some_and(|parent| parent.role == Role::Harness && parent.session.as_deref() == Some(session));
            let part = if nexus || (under_harness && !is_shell(first)) {
                Part::Mcp
            } else if tree.iter().any(|process| process.role == Role::Build) {
                Part::Builds
            } else {
                Part::Commands
            };
            parts.entry(part).or_default().push(item_of(first, &tree, nexus));
        }

        let mut total = Usage::default();
        let groups = parts
            .into_iter()
            .map(|(part, items)| {
                let mut usage = Usage::default();
                for item in &items {
                    usage.add(&item.usage);
                }
                total.add(&usage);
                Group { part, usage, items }
            })
            .collect();
        Self {
            session: session.to_string(),
            total,
            groups,
        }
    }

    /// The groups, the largest by `metric` first; their items too. Equal values keep the parts' own order.
    pub fn ordered(&self, metric: Metric) -> Vec<Group> {
        let mut groups = self.groups.clone();
        for group in &mut groups {
            group
                .items
                .sort_by(|a, b| b.usage.value(metric).total_cmp(&a.usage.value(metric)));
        }
        groups.sort_by(|a, b| {
            b.usage
                .value(metric)
                .total_cmp(&a.usage.value(metric))
                .then(a.part.cmp(&b.part))
        });
        groups
    }

    /// The part that opens by itself: the one with the most use by `metric`. None when nothing uses any.
    pub fn opens(&self, metric: Metric) -> Option<Part> {
        self.ordered(metric)
            .first()
            .filter(|group| group.usage.value(metric) > 0.0)
            .map(|group| group.part)
    }

    /// A group's share of the whole by `metric`, 0 to 1.
    pub fn share(&self, part: Part, metric: Metric) -> f64 {
        let total = self.total.value(metric);
        if total <= 0.0 {
            return 0.0;
        }
        self.groups
            .iter()
            .find(|group| group.part == part)
            .map_or(0.0, |group| group.usage.value(metric) / total)
    }

    /// The process an item's Stop may end: the first process of one of this session's own command, build or server
    /// trees. Never the harness (that is the session's Stop) and never a subsession's.
    pub fn stoppable(&self, pid: u32) -> bool {
        self.groups
            .iter()
            .filter(|group| matches!(group.part, Part::Mcp | Part::Commands | Part::Builds))
            .flat_map(|group| &group.items)
            .any(|item| item.pid == pid && !item.nexus)
    }
}

/// The child of `session` on the way from `session` down to `owner`.
fn direct_child(owner: &str, session: &str, parents: &HashMap<String, String>) -> Option<String> {
    let mut at = owner.to_string();
    for _ in 0..64 {
        let parent = parents.get(&at)?;
        if parent == session {
            return Some(at);
        }
        at = parent.clone();
    }
    None
}

/// The first process of `process`'s tree: up its parents while they are this session's and not its harness.
fn root(process: &ProcSample, session: &str, by_pid: &HashMap<u32, &ProcSample>) -> u32 {
    let mut at = process;
    for _ in 0..64 {
        match by_pid.get(&at.ppid) {
            Some(parent) if parent.session.as_deref() == Some(session) && parent.role != Role::Harness => at = parent,
            _ => break,
        }
    }
    at.pid
}

fn item_of(first: &ProcSample, tree: &[&ProcSample], nexus: bool) -> Item {
    let mut usage = Usage::default();
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    for process in tree {
        usage.add(&Usage::of(process));
        if !is_shell(process) {
            *counts.entry(process.name.clone()).or_default() += 1;
        }
    }
    let mut programs: Vec<(String, u32)> = counts.into_iter().collect();
    programs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Item {
        label: label(first, tree),
        pid: first.pid,
        session: None,
        nexus,
        programs,
        age_s: first.age_s,
        usage,
    }
}

/// What a tree reads as. A shell's command is the text it runs (inside the `eval '…'` an agent wraps it in); a
/// program is its name and first plain argument.
fn label(first: &ProcSample, tree: &[&ProcSample]) -> String {
    if is_shell(first) {
        if let Some(command) = shell_command(&first.args) {
            return command;
        }
        // No `-c`: an interactive shell; name it by what it runs.
        if let Some(child) = tree
            .iter()
            .find(|process| !is_shell(process) && process.ppid == first.pid)
        {
            return program_line(child);
        }
        return first.name.clone();
    }
    program_line(first)
}

fn program_line(process: &ProcSample) -> String {
    match process.args.iter().find(|arg| !arg.starts_with('-')) {
        // `node script` names already carry the script.
        Some(arg) if !process.name.contains(' ') => format!("{} {}", process.name, short(arg)),
        _ => process.name.clone(),
    }
}

/// The last part of a path, or the text as it is.
fn short(arg: &str) -> &str {
    if arg.contains('/') && !arg.contains(' ') {
        arg.rsplit('/').next().unwrap_or(arg)
    } else {
        arg
    }
}

/// The command a shell runs with `-c`, without an agent's wrapping: Claude Code runs
/// `source <snapshot> && eval '<command>' < /dev/null && pwd -P >| <file>`.
pub fn shell_command(args: &[String]) -> Option<String> {
    let at = args
        .iter()
        .position(|arg| arg == "-c" || arg == "-lc" || arg == "-ic")?;
    let text = args[at + 1..].iter().find(|arg| !arg.starts_with('-'))?;
    let command = match text.find("eval '") {
        Some(start) => {
            let inner = &text[start + "eval '".len()..];
            // The command's own quotes come escaped as `'\''`; the wrapper's quote ends it.
            let mut end = inner.len();
            let mut search = 0;
            while let Some(found) = inner[search..].find('\'') {
                let at = search + found;
                if inner[at..].starts_with("'\\''") {
                    search = at + 4;
                    continue;
                }
                end = at;
                break;
            }
            inner[..end].replace("'\\''", "'")
        }
        None => text.clone(),
    };
    let command = command.split_whitespace().collect::<Vec<_>>().join(" ");
    (!command.is_empty()).then_some(command)
}

#[cfg(test)]
#[path = "breakdown_tests.rs"]
mod tests;
