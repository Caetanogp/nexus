//! Windows: each session's agent runs in a Job Object of its own ([`nexus_process_tree::Job`]), held here by the
//! agent's pid. A stop ends the job, so it reaches every process the agent started, also one that left its console.
//! When this process ends, a crash included, Windows closes the jobs and ends what is in them.
//!
//! The agent joins its job just after it starts. A process it starts in that first instant stays out of the job; an
//! agent takes far longer to start its MCP servers and shells. Plan probes get no job: they must outlive an app that
//! quits ([`crate::process::retire`]). Elsewhere every function here does nothing.

#[cfg(windows)]
use std::collections::HashMap;
#[cfg(windows)]
use std::sync::{Mutex, OnceLock};

#[cfg(windows)]
fn jobs() -> &'static Mutex<HashMap<u32, nexus_process_tree::Job>> {
    static JOBS: OnceLock<Mutex<HashMap<u32, nexus_process_tree::Job>>> = OnceLock::new();
    JOBS.get_or_init(Mutex::default)
}

/// Puts the agent `pid` in a new job, held until [`release`]. An agent that cannot join one runs as before, and a
/// stop falls back to `taskkill /T`.
pub fn hold(pid: u32) {
    #[cfg(windows)]
    {
        let job = nexus_process_tree::Job::new().and_then(|job| job.assign(pid).map(|()| job));
        match job {
            Ok(job) => {
                if let Ok(mut jobs) = jobs().lock() {
                    jobs.insert(pid, job);
                }
            }
            Err(error) => eprintln!("nexus-workbench: agent {pid} runs without a job object: {error}"),
        }
    }
    #[cfg(not(windows))]
    let _ = pid;
}

/// Ends every process in the job of the agent `pid`, and keeps the job. False when the agent has no job.
pub fn end(pid: u32) -> bool {
    #[cfg(windows)]
    return jobs()
        .lock()
        .ok()
        .and_then(|jobs| jobs.get(&pid).map(|job| job.end().is_ok()))
        .unwrap_or(false);
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}

/// Lets go of the job of the agent `pid`, which was reaped: closing it ends what the agent left running. False when
/// the agent had no job.
pub fn release(pid: u32) -> bool {
    #[cfg(windows)]
    return jobs().lock().ok().and_then(|mut jobs| jobs.remove(&pid)).is_some();
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}

#[cfg(test)]
#[path = "run_job_tests.rs"]
mod tests;
