use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Utc;
use futures::StreamExt;
use tokio::time::Instant;

use super::cache::{self, Round};
use super::profile_revision::{Revision, profile_revision};
use super::report::{Installation, Inventory, ReportOptions, Stops, UsageReport, report_with_scopes};
use super::{PlanLogin, PlanReads, ReadMode, prepare_with};
use crate::event::SessionAgent;
use crate::harness::harness;
use crate::linked::SubsessionAgents;
use crate::plan_book::LoginReading;
use crate::plans::PlanUsage;

const ROUND_TIMEOUT: Duration = Duration::from_secs(30);
const OWN_ONLY: &str = "Desktop accounts are unavailable. This report includes only the agents' own logins.";
const CACHE_UNAVAILABLE: &str = "Nexus could not use the local usage cache. No new quota check ran.";
const CACHE_BUSY: &str = "Another usage check is running. Try again in a moment.";

type Profiles = HashMap<PlanLogin, Revision>;

/// Read all installed agents once per cooldown and apply the query to those readings.
/// This path has no workbench instance, account adoption, tier update, or Nexus sign-in.
pub async fn standalone_report(
    data: Option<&Path>,
    cwd: &Path,
    env: &HashMap<String, String>,
    agent: Option<SessionAgent>,
    model: Option<&str>,
) -> UsageReport {
    let lookup = |name: &str| env.get(name).cloned();
    let home = nexus_client::config::home_dir(&lookup);
    let accounts = data.map(|data| data.join("accounts"));
    let cache_dir = data.map(|data| data.join("usage"));
    let programs: HashMap<_, _> = SessionAgent::ALL
        .into_iter()
        .filter_map(|agent| {
            let coding = agent.coding()?;
            let program = nexus_client::agents::find_agent(coding, env, cfg!(windows), cwd)
                .ok()
                .flatten()?;
            // Probes run from a neutral folder.
            let program = if program.is_absolute() {
                program
            } else {
                cwd.join(program)
            };
            Some((agent, program))
        })
        .collect();
    let inventory: Inventory = SessionAgent::ALL
        .into_iter()
        .map(|agent| {
            let installation = if programs.contains_key(&agent) {
                Installation::Installed
            } else {
                Installation::NotInstalled
            };
            (agent, installation)
        })
        .collect();

    let inputs = ProbeInputs {
        programs: &programs,
        accounts: accounts.as_deref(),
        home: &home,
        env,
    };
    let mut notes = Vec::new();
    let round = if let Some(dir) = cache_dir.as_deref() {
        read_round(dir, &inputs, &mut notes).await
    } else {
        notes.push(CACHE_UNAVAILABLE);
        Round::reserved()
    };

    render_report(round, &inputs, &inventory, agent, model, notes)
}

fn render_report(
    round: Round,
    inputs: &ProbeInputs<'_>,
    inventory: &Inventory,
    agent: Option<SessionAgent>,
    model: Option<&str>,
    mut notes: Vec<&str>,
) -> UsageReport {
    let root = inputs.accounts_root();
    if root.is_none() {
        notes.push(OWN_ONLY);
    }
    if round.timed_out {
        notes.push("The quota check timed out.");
    }
    if round.plans.is_empty() {
        notes.push("No quota probe completed for this report.");
    }
    let now = Utc::now();
    let checked_at = round.checked_at().unwrap_or(now);
    let mut cached: HashMap<_, _> = round
        .plans
        .into_iter()
        .map(|reading| (reading.login(), reading))
        .collect();
    let (plans, scopes): (Vec<_>, Vec<_>) = SessionAgent::ALL
        .into_iter()
        .filter(|agent| inputs.programs.contains_key(agent) && harness(*agent).reads_plan_usage())
        .flat_map(|agent| {
            ReadMode::Report
                .profiles(root, agent)
                .into_iter()
                .map(move |(account, dir)| ((agent, account), dir))
        })
        .map(|(login, dir)| {
            if let Some(reading) = cached.remove(&login) {
                let revision = inputs.revision(&login, dir.as_deref());
                reading.for_profile(revision.as_ref())
            } else {
                (PlanUsage::signed_out(login.0, login.1), vec![])
            }
        })
        .unzip();
    let readings: Vec<_> = plans
        .iter()
        .map(|plan| LoginReading::direct(plan, false, false))
        .collect();
    let mut result = report_with_scopes(
        &readings,
        Some(&scopes),
        now,
        ReportOptions {
            agent,
            model,
            via: None,
            subsessions: SubsessionAgents::default(),
            inventory: Some(inventory),
            stops: &Stops::new(),
        },
    );
    result.checked_at = checked_at;
    result
        .agents
        .sort_by_key(|row| SessionAgent::ALL.iter().position(|agent| *agent == row.agent));
    for note in notes {
        result.add_note(note);
    }
    result
}

fn subscription_env(agent: SessionAgent, env: &HashMap<String, String>) -> HashMap<String, String> {
    let mut env = env.clone();
    if let Some(coding) = agent.coding() {
        let entry = coding.entry();
        for name in entry.billing.plan_overrides {
            env.remove(*name);
        }
        // A launch token would replace the saved login, including for extra profiles.
        if let Some(token) = entry.sign_in.token_var {
            env.remove(token);
        }
    }
    env
}

struct ProbeInputs<'a> {
    programs: &'a HashMap<SessionAgent, PathBuf>,
    accounts: Option<&'a Path>,
    home: &'a Path,
    env: &'a HashMap<String, String>,
}

impl ProbeInputs<'_> {
    fn accounts_root(&self) -> Option<&Path> {
        self.accounts.filter(|root| root.read_dir().is_ok())
    }

    fn revision(&self, login: &PlanLogin, extra: Option<&Path>) -> Option<Revision> {
        let lookup = |name: &str| self.env.get(name).cloned();
        let profile = match extra {
            Some(path) => path.to_path_buf(),
            None if login.1.is_none() => crate::accounts::profile_dir(login.0, self.home, &lookup)?,
            None => return None,
        };
        let claude_state = (login.0 == SessionAgent::Claude)
            .then(|| {
                extra
                    .map(|dir| dir.join(".claude.json"))
                    .or_else(|| crate::plans::claude_state_file(&lookup))
            })
            .flatten();
        profile_revision(login.0, self.programs.get(&login.0)?, &profile, claude_state.as_deref())
    }

    fn prepare(&self) -> (PlanReads, Profiles) {
        let mut profiles = Profiles::new();
        let reads = prepare_with(
            SessionAgent::ALL,
            |agent| self.programs.get(&agent).cloned(),
            |_, _| {},
            |agent| subscription_env(agent, self.env),
            self.accounts_root(),
            ReadMode::Report,
            |agent, mut probe, depth| {
                let login = (agent, probe.account.clone());
                if let Some(dir) = &mut probe.dir {
                    *dir = dir.canonicalize().ok()?;
                }
                let revision = self.revision(&login, probe.dir.as_deref())?;
                let read = harness(agent).read_plan(probe, depth)?;
                profiles.insert(login, revision);
                Some(read)
            },
        );
        (reads, profiles)
    }
}

async fn read_round(dir: &Path, inputs: &ProbeInputs<'_>, notes: &mut Vec<&str>) -> Round {
    let _lock = match cache::lock(dir, Instant::now() + ROUND_TIMEOUT).await {
        Ok(lock) => lock,
        Err(error) => {
            notes.push(if error.kind() == std::io::ErrorKind::TimedOut {
                CACHE_BUSY
            } else {
                CACHE_UNAVAILABLE
            });
            return Round::reserved();
        }
    };
    if let Some(round) = cache::read(dir) {
        notes.push(if round.finished() {
            "This report uses the last quota check. Nexus checks at most once a minute."
        } else {
            "The last quota check did not finish. Nexus checks at most once a minute."
        });
        return round;
    }

    // Reserve the cooldown before starting any child. A process that exits mid-read leaves an empty round.
    let mut round = Round::reserved();
    if cache::write(dir, &round).is_err() {
        notes.push(CACHE_UNAVAILABLE);
        return round;
    }

    let (reads, profiles) = inputs.prepare();
    collect_round(&mut round, reads, &profiles).await;

    if cache::write(dir, &round).is_err() {
        notes.push("Nexus could not save the quota readings. The cooldown still applies.");
    }
    round
}

async fn collect_round(round: &mut Round, reads: PlanReads, profiles: &Profiles) {
    let (logins, mut results) = reads.into_parts();
    let mut slots = Vec::new();
    slots.resize_with(logins.len(), || None);
    let finished = tokio::time::timeout(ROUND_TIMEOUT, async {
        while let Some((index, plan)) = results.next().await {
            let login = &logins[index];
            slots[index] = Some(cache::Reading::new(plan, login, profiles[login]));
        }
    })
    .await;
    round.plans = slots.into_iter().flatten().collect();
    round.completed(finished.is_err());
}

#[cfg(test)]
#[path = "standalone_tests.rs"]
mod tests;
