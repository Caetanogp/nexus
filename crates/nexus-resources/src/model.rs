//! The data a snapshot holds. Its JSON form is one line of the resource log, so field names stay short and stable.

use serde::{Deserialize, Serialize};

/// What a process is to Nexus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The desktop app's own process: GPUI, its views and its threads.
    App,
    /// Chromium's processes for the app's web views (CEF): renderers, GPU, network.
    Web,
    /// The background service that keeps agents running when the app quits.
    Service,
    /// Nexus's own helpers that an agent runs: the built-in MCP servers (`--mcp`, `--browser-mcp`).
    NexusMcp,
    /// A coding agent's harness: Claude Code, Codex and the like.
    Harness,
    /// A build tool that an agent or a terminal runs: cargo, rustc, a C compiler, a linker.
    Build,
    /// Any other tool that an agent or a terminal runs: a shell, git, node, an MCP server.
    Tool,
    /// Everything else on the computer.
    #[default]
    Other,
}

/// The three answers to "who uses it": Nexus's code, the agent harnesses, or the work they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Nexus,
    Harness,
    Tools,
    Other,
}

impl Role {
    pub fn category(self) -> Category {
        match self {
            Role::App | Role::Web | Role::Service | Role::NexusMcp => Category::Nexus,
            Role::Harness => Category::Harness,
            Role::Build | Role::Tool => Category::Tools,
            Role::Other => Category::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Role::App => "app",
            Role::Web => "web (CEF)",
            Role::Service => "service",
            Role::NexusMcp => "nexus mcp",
            Role::Harness => "harness",
            Role::Build => "build",
            Role::Tool => "tool",
            Role::Other => "other",
        }
    }
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Nexus => "Nexus",
            Category::Harness => "Harness",
            Category::Tools => "Tools",
            Category::Other => "Other",
        }
    }
}

/// One role's use, within one session or outside any session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupUsage {
    pub role: Role,
    /// The session's `NEXUS_SESSION_ID`, None outside a session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub procs: u32,
    /// Percent of one CPU core: 200 is two cores busy.
    pub cpu: f32,
    /// Resident memory in MiB. Shared pages count once per process, so web processes read high.
    pub rss_mb: u32,
    pub read_mb_s: f32,
    pub write_mb_s: f32,
    /// Major page faults a second: pages read back from swap or disk. A high count means memory thrashes.
    pub majflt_s: f32,
    /// Processes in uninterruptible sleep (state D), mostly waiting on the disk.
    pub blocked: u32,
}

/// One process, for the top lists.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProcUsage {
    pub pid: u32,
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub name: String,
    pub cpu: f32,
    pub rss_mb: u32,
}

/// One process in full, with its parent and rates: what the Resources page splits a session by
/// ([`crate::breakdown`]). Not written to the log: a snapshot keeps only the [`ProcUsage`] top list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProcSample {
    pub pid: u32,
    pub ppid: u32,
    pub role: Role,
    pub session: Option<String>,
    /// A short name ([`ProcUsage::name`]).
    pub name: String,
    /// The arguments after the program, as far as the sampler keeps them.
    pub args: Vec<String>,
    /// Percent of one CPU core.
    pub cpu: f32,
    pub rss_mb: u32,
    pub read_mb_s: f32,
    pub write_mb_s: f32,
    /// How long it has run, in seconds.
    pub age_s: u64,
}

/// The system as a whole.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SystemUsage {
    pub cpus: u32,
    /// Percent of all CPUs busy: 100 is every core.
    pub cpu_busy: f32,
    pub mem_total_mb: u32,
    pub mem_available_mb: u32,
    pub swap_total_mb: u32,
    pub swap_used_mb: u32,
    /// Data written by programs that the kernel has not put on disk yet.
    pub dirty_mb: u32,
    pub writeback_mb: u32,
    /// Pressure stall information, the share of the last ten seconds that some task waited (`some`) or every task
    /// waited (`full`) for the resource. None where the kernel does not report it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub psi: Option<Pressure>,
    pub load1: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pressure {
    pub cpu_some: f32,
    pub mem_some: f32,
    pub mem_full: f32,
    pub io_some: f32,
    pub io_full: f32,
}

/// What a session's harness is and where it works.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// One sample: a line of the resource log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Unix time in milliseconds.
    pub t: u64,
    /// The time since the sample before. Much longer than the recorder's interval means the computer stalled.
    pub interval_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_pid: Option<u32>,
    pub system: SystemUsage,
    pub groups: Vec<GroupUsage>,
    #[serde(default)]
    pub sessions: Vec<SessionInfo>,
    /// The processes with the most memory, any role.
    pub top: Vec<ProcUsage>,
}

impl GroupUsage {
    pub fn empty(role: Role, session: Option<String>) -> Self {
        Self {
            role,
            session,
            procs: 0,
            cpu: 0.0,
            rss_mb: 0,
            read_mb_s: 0.0,
            write_mb_s: 0.0,
            majflt_s: 0.0,
            blocked: 0,
        }
    }

    pub fn add(&mut self, other: &GroupUsage) {
        self.procs += other.procs;
        self.cpu += other.cpu;
        self.rss_mb += other.rss_mb;
        self.read_mb_s += other.read_mb_s;
        self.write_mb_s += other.write_mb_s;
        self.majflt_s += other.majflt_s;
        self.blocked += other.blocked;
    }
}

impl Snapshot {
    /// The groups that `keep` picks, summed, labelled `role`.
    pub fn total(&self, role: Role, keep: impl Fn(&GroupUsage) -> bool) -> GroupUsage {
        let mut total = GroupUsage::empty(role, None);
        for group in self.groups.iter().filter(|group| keep(group)) {
            total.add(group);
        }
        total
    }

    /// The groups of one category, summed.
    pub fn category_total(&self, category: Category) -> GroupUsage {
        let role = match category {
            Category::Nexus => Role::App,
            Category::Harness => Role::Harness,
            Category::Tools => Role::Tool,
            Category::Other => Role::Other,
        };
        self.total(role, |group| group.role.category() == category)
    }
}
