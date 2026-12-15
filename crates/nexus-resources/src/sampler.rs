//! Turns two reads of the process table into rates: CPU, disk I/O and page faults since the sample before.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::classify::{Facts, classify, find_app};
use crate::model::{GroupUsage, ProcSample, ProcUsage, Role, SessionInfo, Snapshot, SystemUsage};
use crate::procfs::{self, Identity, PAGE_BYTES, RawProc, RawSystem, TICKS_PER_SECOND};

/// A pid and its start time: one process, even after the pid is reused.
type Key = (u32, u64);

#[derive(Clone, Copy, Default)]
struct Counters {
    cpu_ticks: u64,
    majflt: u64,
    io: Option<(u64, u64)>,
}

/// How many processes the top list holds.
const TOP: usize = 8;
const MIB: f64 = 1024.0 * 1024.0;

/// Which processes' `/proc/<pid>/io` a sample reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum IoScope {
    /// Every process: the report's groups include other programs' disk I/O.
    #[default]
    All,
    /// Nexus's processes and sessions' processes only. See [`Sampler::io_for_nexus_only`].
    Nexus,
}

/// Samples the computer. Keep one and call [`Sampler::sample`] at an interval: the first sample has no rates.
pub struct Sampler {
    /// The app's pid. None looks for it on each sample, as the report does from its own process.
    app: Option<u32>,
    this: u32,
    io_scope: IoScope,
    identities: HashMap<Key, Identity>,
    cwds: HashMap<Key, Option<String>>,
    before: HashMap<Key, Counters>,
    /// The processes the last sample found to be Nexus's or a session's (any role but [`Role::Other`]).
    watched: HashSet<Key>,
    /// How many `io` files the last sample read.
    io_reads: usize,
    system_before: Option<RawSystem>,
    at_before: Option<Instant>,
}

impl Sampler {
    /// A sampler for the app at `app`, or for whichever app runs when None.
    pub fn new(app: Option<u32>) -> Self {
        Self {
            app,
            this: std::process::id(),
            io_scope: IoScope::All,
            identities: HashMap::new(),
            cwds: HashMap::new(),
            before: HashMap::new(),
            watched: HashSet::new(),
            io_reads: 0,
            system_before: None,
            at_before: None,
        }
    }

    /// Reads disk I/O only for the processes the last sample found to be Nexus's or a session's, and for processes
    /// new since then. Every other process gets no I/O rate: its group's I/O reads zero. `stat` is still read for
    /// every process, as the process tree needs each parent.
    pub fn io_for_nexus_only(mut self) -> Self {
        self.io_scope = IoScope::Nexus;
        self
    }

    /// How many `/proc/<pid>/io` files the last sample read.
    pub fn io_reads(&self) -> usize {
        self.io_reads
    }

    /// Forgets the time and the computer's counters of the last sample, so the next sample primes again: it has no
    /// rates. A sampler that paused for a while calls it, so its first rates do not average over the pause.
    pub fn restart(&mut self) {
        self.at_before = None;
        self.system_before = None;
    }

    /// Whether a sample reads `process`'s `io`.
    fn wants_io(&self, process: &RawProc) -> bool {
        let key = (process.pid, process.start);
        match self.io_scope {
            IoScope::All => true,
            IoScope::Nexus => self.watched.contains(&key) || !self.before.contains_key(&key),
        }
    }

    pub fn sample(&mut self) -> std::io::Result<Snapshot> {
        self.sample_procs().map(|(snapshot, _)| snapshot)
    }

    /// [`Sampler::sample`], with every process in full beside the snapshot: what the Resources page splits a
    /// session by ([`crate::breakdown`]).
    pub fn sample_procs(&mut self) -> std::io::Result<(Snapshot, Vec<ProcSample>)> {
        let mut io_reads = 0;
        let raw = procfs::processes(|process| {
            let wanted = self.wants_io(process);
            io_reads += usize::from(wanted);
            wanted
        })?;
        self.io_reads = io_reads;
        let uptime = procfs::uptime();
        let system = procfs::system()?;
        let now = Instant::now();
        let seconds = self
            .at_before
            .map(|before| now.duration_since(before).as_secs_f64())
            .filter(|seconds| *seconds > 0.0);

        // Identities of new processes; forget the ones that ended.
        let keys: Vec<Key> = raw.iter().map(|process| (process.pid, process.start)).collect();
        for key in &keys {
            self.identities.entry(*key).or_insert_with(|| procfs::identity(key.0));
        }
        let alive: std::collections::HashSet<Key> = keys.iter().copied().collect();
        self.identities.retain(|key, _| alive.contains(key));
        self.cwds.retain(|key, _| alive.contains(key));

        let facts: Vec<Facts> = raw
            .iter()
            .map(|process| {
                let identity = &self.identities[&(process.pid, process.start)];
                Facts {
                    pid: process.pid,
                    ppid: process.ppid,
                    comm: process.comm.clone(),
                    program: identity.program.clone(),
                    args: identity.args.clone(),
                    session: identity.session.clone(),
                }
            })
            .collect();
        let app = self.app.or_else(|| find_app(&facts, self.this));
        let roles = classify(&facts, app);

        let mut groups: BTreeMap<(Role, Option<String>), GroupUsage> = BTreeMap::new();
        let mut procs = Vec::with_capacity(raw.len());
        let mut full = Vec::with_capacity(raw.len());
        let mut sessions: BTreeMap<String, SessionInfo> = BTreeMap::new();
        for (process, facts) in raw.iter().zip(&facts) {
            let key = (process.pid, process.start);
            let (role, session) = roles.get(&process.pid).cloned().unwrap_or((Role::Other, None));
            let rates = Rates::between(self.before.get(&key), process, seconds);
            let rss_mb = (process.rss_pages * PAGE_BYTES) as f64 / MIB;
            let group = groups
                .entry((role, session.clone()))
                .or_insert_with(|| GroupUsage::empty(role, session.clone()));
            group.procs += 1;
            group.cpu += rates.cpu;
            group.rss_mb += rss_mb.round() as u32;
            group.read_mb_s += rates.read_mb_s;
            group.write_mb_s += rates.write_mb_s;
            group.majflt_s += rates.majflt_s;
            group.blocked += u32::from(process.state == 'D');
            if role == Role::Harness
                && let Some(id) = &session
                && !sessions.contains_key(id)
            {
                let cwd = self.cwds.entry(key).or_insert_with(|| procfs::cwd(process.pid)).clone();
                sessions.insert(
                    id.clone(),
                    SessionInfo {
                        id: id.clone(),
                        agent: name(facts, role),
                        cwd,
                    },
                );
            }
            full.push(ProcSample {
                pid: process.pid,
                ppid: process.ppid,
                role,
                session: session.clone(),
                name: name(facts, role),
                args: facts.args.clone(),
                cpu: round1(rates.cpu),
                rss_mb: rss_mb.round() as u32,
                read_mb_s: round1(rates.read_mb_s),
                write_mb_s: round1(rates.write_mb_s),
                age_s: uptime
                    .map(|up| (up - process.start as f64 / TICKS_PER_SECOND).max(0.0) as u64)
                    .unwrap_or(0),
            });
            procs.push(ProcUsage {
                pid: process.pid,
                role,
                session,
                name: name(facts, role),
                cpu: round1(rates.cpu),
                rss_mb: rss_mb.round() as u32,
            });
        }

        procs.sort_by_key(|process| std::cmp::Reverse(process.rss_mb));
        procs.truncate(TOP);
        let groups = groups
            .into_values()
            .map(|mut group| {
                group.cpu = round1(group.cpu);
                group.read_mb_s = round1(group.read_mb_s);
                group.write_mb_s = round1(group.write_mb_s);
                group.majflt_s = round1(group.majflt_s);
                group
            })
            .collect();
        let snapshot = Snapshot {
            t: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|since| since.as_millis() as u64)
                .unwrap_or(0),
            interval_ms: seconds.map(|seconds| (seconds * 1000.0) as u64).unwrap_or(0),
            app_pid: app,
            system: system_usage(&system, self.system_before.as_ref()),
            groups,
            sessions: sessions.into_values().collect(),
            top: procs,
        };

        self.before = raw
            .iter()
            .map(|process| {
                (
                    (process.pid, process.start),
                    Counters {
                        cpu_ticks: process.cpu_ticks,
                        majflt: process.majflt,
                        io: process.io,
                    },
                )
            })
            .collect();
        self.watched = full
            .iter()
            .zip(&raw)
            .filter(|(sample, _)| sample.role != Role::Other)
            .map(|(_, process)| (process.pid, process.start))
            .collect();
        self.system_before = Some(system);
        self.at_before = Some(now);
        Ok((snapshot, full))
    }
}

#[derive(Default)]
struct Rates {
    cpu: f32,
    read_mb_s: f32,
    write_mb_s: f32,
    majflt_s: f32,
}

impl Rates {
    /// The rates since `before`. A process that started since then counts from zero, so its first sample shows
    /// its whole use so far, spread over the interval. A process seen before without its `io` read (or readable)
    /// has no I/O rate yet: its total so far is not this interval's.
    fn between(before: Option<&Counters>, now: &RawProc, seconds: Option<f64>) -> Self {
        let Some(seconds) = seconds else {
            return Self::default();
        };
        let io = match (before.map(|before| before.io), now.io) {
            (Some(Some((read_before, write_before))), Some((read, write))) => {
                (read.saturating_sub(read_before), write.saturating_sub(write_before))
            }
            (None, Some(io)) => io,
            _ => (0, 0),
        };
        let before = before.copied().unwrap_or_default();
        Self {
            cpu: (now.cpu_ticks.saturating_sub(before.cpu_ticks) as f64 / TICKS_PER_SECOND / seconds * 100.0) as f32,
            read_mb_s: (io.0 as f64 / MIB / seconds) as f32,
            write_mb_s: (io.1 as f64 / MIB / seconds) as f32,
            majflt_s: (now.majflt.saturating_sub(before.majflt) as f64 / seconds) as f32,
        }
    }
}

fn system_usage(now: &RawSystem, before: Option<&RawSystem>) -> SystemUsage {
    let cpu_busy = before
        .map(|before| {
            let total = now.cpu_total.saturating_sub(before.cpu_total) as f64;
            let idle = now.cpu_idle.saturating_sub(before.cpu_idle) as f64;
            if total > 0.0 {
                (total - idle) / total * 100.0
            } else {
                0.0
            }
        })
        .unwrap_or(0.0);
    let mb = |kb: u64| (kb / 1024) as u32;
    SystemUsage {
        cpus: now.cpus,
        cpu_busy: round1(cpu_busy as f32),
        mem_total_mb: mb(now.mem_total_kb),
        mem_available_mb: mb(now.mem_available_kb),
        swap_total_mb: mb(now.swap_total_kb),
        swap_used_mb: mb(now.swap_total_kb.saturating_sub(now.swap_free_kb)),
        dirty_mb: mb(now.dirty_kb),
        writeback_mb: mb(now.writeback_kb),
        psi: now.psi.clone(),
        load1: now.load1,
    }
}

/// A short name: the program, and a web process's type.
fn name(facts: &Facts, role: Role) -> String {
    let program = if facts.program.is_empty() {
        facts.comm.clone()
    } else {
        facts.program.clone()
    };
    if role == Role::Web
        && let Some(kind) = facts.args.iter().find_map(|arg| arg.strip_prefix("--type="))
    {
        return format!("{program} ({kind})");
    }
    if matches!(program.as_str(), "node" | "bun")
        && let Some(script) = facts.args.first()
    {
        return format!("{program} {}", script.rsplit('/').next().unwrap_or(script));
    }
    program
}

fn round1(value: f32) -> f32 {
    (value * 10.0).round() / 10.0
}

#[cfg(test)]
#[path = "sampler_tests.rs"]
mod tests;
