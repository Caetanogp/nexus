//! How long each step of a new session's start took, as one line in the service's log. It shows where the time goes
//! while the app says "Starting":
//!
//! `nexus-workbench: session t_ab12 started in 3.42 s: mentions 210 ms, worktree 2.10 s, checkpoint 120 ms, launch 800 ms, spawn 5 ms, rest 180 ms`
//!
//! A start is timed from the creation request ([`crate::api::Api`]'s `thread_create`) until its first message reached
//! the agent. The steps it passes through mark their end with [`mark`]. A step under a millisecond stays out of the
//! line. The line is written when the start's last part ends: after the setup script, when the first message waits for
//! one ([`crate::setup`]).
//!
//! The timing travels in a task-local value. [`mark`] does nothing outside a timed start, so the same steps of a
//! later message are not timed.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

tokio::task_local! {
    static CURRENT: Timing;
}

/// One start's timing. Clones share it; the line is written when the last clone drops.
#[derive(Clone)]
pub(crate) struct Timing(Arc<Mutex<Steps>>);

struct Steps {
    started: Instant,
    last: Instant,
    id: Option<String>,
    failed: bool,
    steps: Vec<(&'static str, Duration)>,
}

impl Timing {
    pub(crate) fn new() -> Timing {
        let now = Instant::now();
        Timing(Arc::new(Mutex::new(Steps {
            started: now,
            last: now,
            id: None,
            failed: false,
            steps: Vec::new(),
        })))
    }

    /// Runs `work` with this timing as the current one.
    pub(crate) async fn scope<F: Future>(self, work: F) -> F::Output {
        CURRENT.scope(self, work).await
    }

    /// The start ended in an error: the line says so.
    pub(crate) fn failed(&self) {
        self.steps().failed = true;
    }

    fn steps(&self) -> std::sync::MutexGuard<'_, Steps> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The timing of the start under way in this task, to carry into a task it spawns.
pub(crate) fn current() -> Option<Timing> {
    CURRENT.try_with(Clone::clone).ok()
}

/// Step `name` of the start under way ended now. Nothing outside a timed start.
pub(crate) fn mark(name: &'static str) {
    let _ = CURRENT.try_with(|timing| {
        let mut steps = timing.steps();
        let now = Instant::now();
        let took = now - steps.last;
        steps.last = now;
        steps.steps.push((name, took));
    });
}

/// The start under way ended in an error. Nothing outside a timed start.
pub(crate) fn failed() {
    let _ = CURRENT.try_with(Timing::failed);
}

/// The session the start under way makes, once its id is known.
pub(crate) fn name(id: &str) {
    let _ = CURRENT.try_with(|timing| timing.steps().id = Some(id.to_string()));
}

impl Drop for Steps {
    fn drop(&mut self) {
        let now = Instant::now();
        let mut steps = std::mem::take(&mut self.steps);
        steps.push(("rest", now - self.last));
        eprintln!(
            "nexus-workbench: {}",
            line(self.id.as_deref(), self.failed, now - self.started, &steps)
        );
    }
}

/// The log line: the session, the outcome and the total, then each step that took a millisecond or more.
fn line(id: Option<&str>, failed: bool, total: Duration, steps: &[(&str, Duration)]) -> String {
    let session = id.map_or_else(|| "new session".to_string(), |id| format!("session {id}"));
    let outcome = if failed { "failed to start after" } else { "started in" };
    let parts = steps
        .iter()
        .filter(|(_, took)| *took >= Duration::from_millis(1))
        .map(|(name, took)| format!("{name} {}", span(*took)))
        .collect::<Vec<_>>();
    let mut text = format!("{session} {outcome} {}", span(total));
    if !parts.is_empty() {
        text.push_str(": ");
        text.push_str(&parts.join(", "));
    }
    text
}

/// "840 ms" under a second, else "2.10 s".
fn span(took: Duration) -> String {
    if took < Duration::from_secs(1) {
        format!("{} ms", took.as_millis())
    } else {
        format!("{:.2} s", took.as_secs_f64())
    }
}

#[cfg(test)]
#[path = "start_timing_tests.rs"]
mod tests;
