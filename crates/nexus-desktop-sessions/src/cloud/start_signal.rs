//! What one cloud start reports about itself: the steps it took for the app's log, and its `signals::record` entry for
//! the app's diagnostics (`nexus_desktop_core::signals`). The heartbeat takes no start timing, so a failed start and a
//! slow one go through the client errors path as a `component` and a `code` of names only.

use std::time::{Duration, Instant};

use nexus_desktop_core::signals::{self, Kind};

/// The longest start that reports nothing: 60 s from the click to the session's first message.
pub const SLOW: Duration = Duration::from_secs(60);

/// The component of a failed start.
pub const FAILED: &str = "cloud_start";

/// The component of a slow start.
pub const SLOW_START: &str = "cloud_start_slow";

/// The signal a start reports, as `signals::record` takes it, or none when it worked and was fast. `laps` are the steps
/// that ended and how long each took; `failed` is the step that stopped the start, with Gateway's own code when it gave
/// one.
pub fn signal(laps: &[(&str, Duration)], failed: Option<(&str, Option<&str>)>) -> Option<(&'static str, String)> {
    if let Some((step, gateway)) = failed {
        return Some((FAILED, code_of(step, gateway)));
    }
    let total: Duration = laps.iter().map(|(_, took)| *took).sum();
    if total <= SLOW {
        return None;
    }
    let (slowest, _) = laps.iter().max_by_key(|(_, took)| *took)?;
    Some((SLOW_START, signals::name(slowest)))
}

/// Step `step` with Gateway's `gateway` code after it, as one name: `running.repo_setup_unavailable`. A code that
/// makes no name, a code with a `.` (the separator), and a code that makes the name over the contract's 64 characters,
/// leave the step alone.
fn code_of(step: &str, gateway: Option<&str>) -> String {
    let step = signals::name(step);
    let Some(gateway) = gateway
        .map(signals::name)
        .filter(|code| code != "other" && !code.contains('.'))
    else {
        return step;
    };
    let joined = format!("{step}.{gateway}");
    if signals::name(&joined) == "other" {
        step
    } else {
        joined
    }
}

/// How long each step of one cloud start took: from the click to the session holding the first message. The steps go to
/// the app's log as one line, and the start's [`signal`] to the app's diagnostics.
pub struct StartClock {
    began: Instant,
    last: Instant,
    laps: Vec<(&'static str, Duration)>,
    /// How many signals this start recorded: at most one.
    recorded: std::cell::Cell<u8>,
}

impl Default for StartClock {
    fn default() -> StartClock {
        StartClock::new()
    }
}

impl StartClock {
    pub fn new() -> StartClock {
        let now = Instant::now();
        StartClock {
            began: now,
            last: now,
            laps: Vec::new(),
            recorded: std::cell::Cell::new(0),
        }
    }

    /// Ends step `name` now.
    pub fn lap(&mut self, name: &'static str) {
        let now = Instant::now();
        self.laps.push((name, now - self.last));
        self.last = now;
    }

    /// Ends step `name` with `result`, which goes back: a failed step is recorded.
    /// A start the person ended ([`super::ENDED`]) is not a failure: it records nothing.
    pub fn step<T>(&mut self, name: &'static str, result: Result<T, String>) -> Result<T, String> {
        match &result {
            Ok(_) => self.lap(name),
            Err(error) if error == super::ENDED => self.lap(name),
            Err(_) => self.failed(name, None),
        }
        result
    }

    /// Ends step `name` with `result`, which goes back: a failed step is recorded, with Gateway's `code` when it gave
    /// one.
    pub fn step_gateway<T, E>(
        &mut self,
        name: &'static str,
        result: Result<T, E>,
        code: impl FnOnce(&E) -> Option<&str>,
    ) -> Result<T, E> {
        match &result {
            Ok(_) => self.lap(name),
            Err(error) => self.failed(name, code(error)),
        }
        result
    }

    /// Ends step `name` that failed with no result to give back.
    pub fn failed(&mut self, name: &'static str, gateway: Option<&str>) {
        self.lap(name);
        self.write(Some((name, gateway)));
    }

    /// How long the start has taken, to its last step's end.
    pub fn total(&self) -> Duration {
        self.last - self.began
    }

    /// Ends a start that worked: records it when it was slow.
    pub fn report(&self) {
        self.write(None);
    }

    fn write(&self, failed: Option<(&str, Option<&str>)>) {
        eprintln!("nexus-desktop-gpui: {}", self.line());
        if let Some((component, code)) = signal(&self.laps, failed) {
            signals::record(Kind::Other, component, &code, false);
            self.recorded.set(self.recorded.get() + 1);
        }
    }

    /// The step line: each step and its time, then the total.
    fn line(&self) -> String {
        let laps = self
            .laps
            .iter()
            .map(|(name, took)| format!("{name} {:.1}s", took.as_secs_f64()))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "cloud start: {laps}; first message in {:.1}s",
            self.total().as_secs_f64()
        )
    }
}

#[cfg(test)]
#[path = "start_signal_tests.rs"]
mod tests;
