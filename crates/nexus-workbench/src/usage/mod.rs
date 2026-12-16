//! Read subscription usage for local agent logins.
//!
//! Report callers share one host read. Rotation and report reads can overlap.
//! Callers wait up to 30 seconds. An outstanding host read still completes after that deadline.
//! Every nonempty completion feeds the book. The last one supplies the login list.
//! A report read can refresh the host's Auto route plans cache for its existing 120-second lifetime.
//!
//! A refusal with no reset expires after five hours. An undated Codex probe cannot clear it.
//! A newer session report that shows room can clear it. A banked reset also clears older refusals.
//!
//! The usage report orders Grok snapshots by their fetch or check time.
//! Desktop still orders session snapshots by receipt. A delayed reply can replace a newer billing snapshot there.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::stream::{FuturesUnordered, Stream};

use crate::accounts;
use crate::event::SessionAgent;
use crate::harness::{PlanDepth, PlanFuture, PlanProbe, harness};
use crate::plans::PlanUsage;

mod cache;
mod cached_limit;
mod model_scope;
mod profile_revision;
pub mod report;
mod standalone;
pub use standalone::standalone_report;
mod stops;
mod workbench;
pub(crate) use workbench::Usage;

#[cfg(test)]
mod tests;

pub use crate::plan_book::PlanLogin;

const REPORT_COOLDOWN: Duration = Duration::from_secs(60);

/// A batch of plan reads, with each agent's own login before its extra accounts.
pub struct PlanReads {
    logins: Vec<PlanLogin>,
    probes: Vec<PlanFuture>,
}

impl PlanReads {
    /// The logins that will be read, in display order. None names the agent's own login.
    pub fn logins(&self) -> &[PlanLogin] {
        &self.logins
    }

    /// Take the login list and the stream that runs their probes concurrently.
    /// Each result carries its index in the login list.
    pub fn into_parts(self) -> (Vec<PlanLogin>, impl Stream<Item = (usize, PlanUsage)>) {
        let results = self
            .probes
            .into_iter()
            .enumerate()
            .map(|(index, probe)| async move { (index, probe.await) })
            .collect::<FuturesUnordered<_>>();
        (self.logins, results)
    }
}

/// Prepare usage reads in agent order. Skip agents with no executable and logins with no plan reader.
/// With an accounts root, call `before_list` for each installed agent before building its environment and listing accounts.
pub fn prepare(
    agents: impl IntoIterator<Item = SessionAgent>,
    find_program: impl FnMut(SessionAgent) -> Option<PathBuf>,
    before_list: impl FnMut(&Path, SessionAgent),
    build_env: impl FnMut(SessionAgent) -> HashMap<String, String>,
    root: Option<&Path>,
    allow_live_probe: bool,
) -> PlanReads {
    prepare_with(
        agents,
        find_program,
        before_list,
        build_env,
        root,
        ReadMode::Host { allow_live_probe },
        |agent, probe, depth| harness(agent).read_plan(probe, depth),
    )
}

/// Prepare the Desktop usage report for its existing logins. Antigravity uses the nonwriting report probe.
pub fn prepare_desktop_report(
    agents: impl IntoIterator<Item = SessionAgent>,
    find_program: impl FnMut(SessionAgent) -> Option<PathBuf>,
    build_env: impl FnMut(SessionAgent) -> HashMap<String, String>,
    root: Option<&Path>,
) -> PlanReads {
    prepare_with(
        agents,
        find_program,
        |_, _| {},
        build_env,
        root,
        ReadMode::DesktopReport,
        |agent, probe, depth| harness(agent).read_plan(probe, depth),
    )
}

#[derive(Clone, Copy)]
enum ReadMode {
    Host { allow_live_probe: bool },
    Report,
    DesktopReport,
}

impl ReadMode {
    fn depth(self, agent: SessionAgent) -> PlanDepth {
        match self {
            Self::Report => PlanDepth::Report,
            Self::DesktopReport if agent == SessionAgent::Antigravity => PlanDepth::Report,
            Self::Host {
                allow_live_probe: false,
            }
            | Self::DesktopReport
                if harness(agent).reads_plan_on_demand() =>
            {
                PlanDepth::CachedOnly
            }
            Self::Host { .. } | Self::DesktopReport => PlanDepth::Limits,
        }
    }

    fn profiles(self, root: Option<&Path>, agent: SessionAgent) -> Vec<(Option<String>, Option<PathBuf>)> {
        let mut profiles = vec![(None, None)];
        let host_profiles = match self {
            Self::Host { .. } => true,
            Self::DesktopReport => agent != SessionAgent::Antigravity,
            Self::Report => false,
        };
        if let Some(root) = root.filter(|_| host_profiles || harness(agent).accounts().is_some()) {
            profiles.extend(accounts::list(root, agent).into_iter().filter_map(|id| {
                let dir = accounts::dir(root, agent, &id).ok();
                // An extra profile that disappears must never be probed as the agent's own login.
                (dir.is_some() || host_profiles).then_some((Some(id), dir))
            }));
        }
        profiles
    }
}

fn prepare_with(
    agents: impl IntoIterator<Item = SessionAgent>,
    mut find_program: impl FnMut(SessionAgent) -> Option<PathBuf>,
    mut before_list: impl FnMut(&Path, SessionAgent),
    mut build_env: impl FnMut(SessionAgent) -> HashMap<String, String>,
    root: Option<&Path>,
    mode: ReadMode,
    mut read_plan: impl FnMut(SessionAgent, PlanProbe, PlanDepth) -> Option<PlanFuture>,
) -> PlanReads {
    let mut logins = vec![];
    let mut probes = vec![];
    for agent in agents {
        let Some(program) = find_program(agent) else { continue };
        if let Some(root) = root {
            before_list(root, agent);
        }
        let env = build_env(agent);
        let depth = mode.depth(agent);
        for (account, dir) in mode.profiles(root, agent) {
            let probe = PlanProbe {
                program: program.clone(),
                env: env.clone(),
                account: account.clone(),
                dir,
                cwd: None,
            };
            if let Some(read) = read_plan(agent, probe, depth) {
                logins.push((agent, account));
                probes.push(read);
            }
        }
    }
    PlanReads { logins, probes }
}

mod host_reader;
pub use host_reader::{PlanReader, install_service_usage_reader, run_plan_reader};
