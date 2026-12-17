//! What a cloud session's start does now and what it has done, for its step row (`workspace/cloud_view.rs`): the machine
//! and Nexus on it as this app sees them, then the host's own steps (`nexus_workbench::cloud_start`). A host that
//! reports no steps leaves the row with its one label.
//!
//! The host's times are on the machine's clock, so a step's length comes from the host's numbers alone.
//!
//! It also says how long the person's starts usually take, from their last [`USUAL_OF`].

use std::convert::Infallible;
use std::time::{Duration, Instant};

use nexus_workbench::cloud_start::{StartStep, StartSteps, StepKind};
use serde_json::{Value, json};

use super::project_start::ProjectRun;
use super::{CloudState, Machines};

/// How often the app asks the host for its steps.
const LOOK: Duration = Duration::from_secs(1);

/// How old the host's answer can be and still say that a step runs: a host that stopped answering holds no start open.
const FRESH: Duration = Duration::from_secs(30);

/// How many past starts say what a start usually takes.
const USUAL_OF: usize = 3;

/// The steps of one start.
#[derive(Debug, Default)]
pub struct Steps {
    began: Option<Instant>,
    /// The machine runs: when it did, and how long that took.
    ready: Option<(Instant, Duration)>,
    /// Nexus answers on the machine: how long that took from there.
    installed: Option<Duration>,
    /// The host's last answer with steps, and when it came.
    host: Option<(StartSteps, Instant)>,
    usual: Option<u64>,
}

/// The steps to show: what runs now and for how long, what finished with how long it took, and the host's step after
/// the last one it listed, which waits.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub running: Option<(&'static str, Duration)>,
    pub done: Vec<(&'static str, Duration)>,
    pub next: Option<StepKind>,
}

/// The host's steps in the order it takes them.
const ORDER: [StepKind; 3] = [StepKind::Code, StepKind::Setup, StepKind::Agent];

impl Steps {
    /// The start begins (again, on Try again) at `now`. `times` are the person's last starts, in seconds.
    pub(super) fn begin(&mut self, times: &[u64], now: Instant) {
        *self = Steps {
            began: Some(now),
            usual: usual(times),
            ..Steps::default()
        };
    }

    pub(super) fn machine_ready(&mut self, now: Instant) {
        if let (Some(began), None) = (self.began, self.ready) {
            self.ready = Some((now, now - began));
        }
    }

    pub(super) fn nexus_ready(&mut self, now: Instant) {
        self.machine_ready(now);
        if let (Some((ready, _)), None) = (self.ready, self.installed) {
            self.installed = Some(now - ready);
        }
    }

    /// The host answered `wb_cloud_setup`. One with no steps (an older host, or a lost answer) keeps the last ones.
    pub(super) fn read(&mut self, answer: &Value, now: Instant) {
        if let Some(steps) = StartSteps::from_setup(answer) {
            self.host = Some((steps, now));
        }
    }

    /// Whether the host says that it gets the code or runs the setup. Those end by the host's own limits, so the start
    /// waits for them. The agent's step has no limit of its own.
    pub(super) fn host_works(&self, now: Instant) -> bool {
        self.host.as_ref().is_some_and(|(steps, at)| {
            now.saturating_duration_since(*at) < FRESH
                && steps
                    .running()
                    .is_some_and(|step| [StepKind::Code.id(), StepKind::Setup.id()].contains(&step.id.as_str()))
        })
    }

    /// What to show at `now`. A running step's time is the host's (`now - startedAt` on its clock) plus the time since
    /// its answer came, so this computer's clock never mixes with the machine's.
    fn shown(&self, now: Instant) -> Shown {
        let Some((host, answered)) = &self.host else {
            return Shown::default();
        };
        let since = now.saturating_duration_since(*answered);
        let own = [
            self.ready.map(|(_, took)| ("Machine ready", took)),
            self.installed.map(|took| ("Nexus installed", took)),
        ];
        let finished = host
            .steps
            .iter()
            .filter(|step| step.finished_at.is_some())
            .filter_map(|step| Some((done_words(step)?, took(step, host.now))));
        Shown {
            running: host
                .running()
                .and_then(|step| Some((running_words(step)?, took(step, host.now) + since))),
            done: own.into_iter().flatten().chain(finished).collect(),
            next: host.steps.last().and_then(|step| next(&step.id)),
        }
    }
}

/// The step the host takes after step `id`; None after its last, or after a step this app does not know.
fn next(id: &str) -> Option<StepKind> {
    let at = ORDER.iter().position(|kind| kind.id() == id)?;
    ORDER.get(at + 1).copied()
}

fn took(step: &StartStep, now: i64) -> Duration {
    Duration::from_millis(step.took_ms(now).try_into().unwrap_or_default())
}

/// A step this app does not know (a later host's) shows nothing.
fn running_words(step: &StartStep) -> Option<&'static str> {
    words(step, RUNNING)
}

/// The words of a step that runs or waits. The agent's names no agent: the view puts the session's own in.
const RUNNING: [&str; 3] = ["Getting the code", "Running the setup", "Starting the agent"];

/// Step `kind`'s words while it runs or waits.
pub fn waiting_words(kind: StepKind) -> &'static str {
    let at = ORDER.iter().position(|one| *one == kind).unwrap_or_default();
    RUNNING[at]
}

fn done_words(step: &StartStep) -> Option<&'static str> {
    words(step, ["Got the code", "Setup done", "Agent started"])
}

fn words(step: &StartStep, [code, setup, agent]: [&'static str; 3]) -> Option<&'static str> {
    [
        (StepKind::Code, code),
        (StepKind::Setup, setup),
        (StepKind::Agent, agent),
    ]
    .into_iter()
    .find(|(kind, _)| kind.id() == step.id)
    .map(|(_, words)| words)
}

/// The minutes a start usually takes: the middle one of the last [`USUAL_OF`] `times` (in seconds). None with fewer.
fn usual(times: &[u64]) -> Option<u64> {
    let mut last = times.get(times.len().checked_sub(USUAL_OF)?..)?.to_vec();
    last.sort_unstable();
    Some(((last[USUAL_OF / 2] + 30) / 60).max(1))
}

/// `times` with `took` after them, cut to what [`usual`] reads.
pub(super) fn with_time(mut times: Vec<u64>, took: Duration) -> Vec<u64> {
    times.push(took.as_secs());
    times.drain(..times.len().saturating_sub(USUAL_OF));
    times
}

impl ProjectRun {
    /// The steps for the start's row.
    pub fn steps(&self) -> Shown {
        self.with_steps(|steps| steps.shown(Instant::now()))
    }

    /// The minutes the person's starts usually take, once they have made enough of them.
    pub fn usual_minutes(&self) -> Option<u64> {
        self.with_steps(|steps| steps.usual)
    }

    /// The host answered `answer`, with the person's last starts `times`, in seconds.
    #[cfg(any(test, feature = "test-support"))]
    pub fn at_step(&self, times: &[u64], answer: &Value) {
        let now = Instant::now();
        self.with_steps(|steps| {
            steps.begin(times, now - Duration::from_secs(59));
            steps.machine_ready(now - Duration::from_secs(18));
            steps.nexus_ready(now);
            steps.read(answer, now);
        });
    }
}

/// `work`'s answer, with `watch` going on beside it until then.
pub(super) async fn beside<T>(work: impl Future<Output = T>, watch: impl Future<Output = Infallible>) -> T {
    tokio::select! {
        done = work => done,
        never = watch => match never {},
    }
}

/// Notes when `machine` runs.
pub(super) async fn watch_machine(machines: &Machines, machine: &str, run: &ProjectRun) -> Infallible {
    loop {
        let runs = machines
            .cloud()
            .iter()
            .any(|one| one.id == machine && one.info.state == CloudState::Ready);
        if runs {
            run.with_steps(|steps| steps.machine_ready(Instant::now()));
        }
        tokio::time::sleep(LOOK).await;
    }
}

/// Keeps the host's steps while it starts the session.
pub(super) async fn watch_host(machines: &Machines, machine: &str, run: &ProjectRun) -> Infallible {
    loop {
        if let Ok(Ok(answer)) = machines.call(machine, "wb_cloud_setup", json!({})).await {
            run.with_steps(|steps| steps.read(&answer, Instant::now()));
        }
        tokio::time::sleep(LOOK).await;
    }
}

#[cfg(test)]
#[path = "start_steps_tests.rs"]
mod tests;
