//! Starting a session's agent so that it ends with the process that started it, even when that process is killed.
//!
//! On Linux the agent gets SIGTERM when its parent ends (`PR_SET_PDEATHSIG`,
//! [`nexus_process_tree::term_on_parent_death`]). Linux sends it when the *thread* that forked the agent ends, not the
//! whole process. So every tied agent is forked on one thread that lives as long as the process. A tokio blocking
//! thread ends after 10 s idle, and its agents would get SIGTERM with it. On Windows the agent joins a Job Object that
//! ends with this process ([`crate::run_job`]). On macOS [`spawn_tied`] is [`crate::process::spawn`]: the launch sweep
//! ([`crate::run_mark::end_orphaned_runs`]) ends what a killed host left.
//!
//! Plan probes are not tied: they must outlive an app that quits ([`crate::process::retire`]).

use tokio::process::Child;

use crate::process::Spawn;

/// [`crate::process::spawn`] for an agent that ends with this process.
pub fn spawn_tied(spec: &Spawn) -> std::io::Result<Child> {
    #[cfg(target_os = "linux")]
    return linux::on_spawner(spec);
    #[cfg(not(target_os = "linux"))]
    {
        let child = crate::process::spawn(spec)?;
        // Windows: the agent joins a job that ends its tree with a stop, or with this process ([`crate::run_job`]).
        if let Some(pid) = child.id() {
            crate::run_job::hold(pid);
        }
        Ok(child)
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn spawn_protected<T: Send + 'static>(
    spec: &Spawn,
    command: std::process::Command,
    start: impl FnOnce(&Spawn, std::process::Command) -> T + Send + 'static,
) -> Option<T> {
    linux::fork_tied(spec, command, start)
}

/// Start the prepared command directly. macOS has no parent-death signal.
/// The run mark lets the startup sweep end orphaned peers.
#[cfg(target_os = "macos")]
pub(crate) fn spawn_protected<T>(
    spec: &Spawn,
    command: std::process::Command,
    start: impl FnOnce(&Spawn, std::process::Command) -> T,
) -> Option<T> {
    Some(start(spec, command))
}

#[cfg(target_os = "linux")]
mod linux {
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Mutex, OnceLock};

    use tokio::process::Child;

    use crate::process::{Spawn, prepare, start};

    type Job = Box<dyn FnOnce() + Send>;

    /// Forks `spec` on the spawner thread, inside the caller's tokio runtime, which reaps the child.
    pub(super) fn on_spawner(spec: &Spawn) -> std::io::Result<Child> {
        fork_tied(spec, prepare(spec)?, start).unwrap_or_else(|| crate::process::spawn(spec))
    }

    pub(super) fn fork_tied<T: Send + 'static>(
        spec: &Spawn,
        mut command: std::process::Command,
        start: impl FnOnce(&Spawn, std::process::Command) -> T + Send + 'static,
    ) -> Option<T> {
        nexus_process_tree::term_on_parent_death(&mut command);
        let runtime = tokio::runtime::Handle::try_current().ok();
        let owned = spec.clone();
        let (answer, answered) = channel();
        let job: Job = Box::new(move || {
            let _entered = runtime.as_ref().map(tokio::runtime::Handle::enter);
            let _ = answer.send(start(&owned, command));
        });
        let sent = spawner().lock().ok().is_some_and(|jobs| jobs.send(job).is_ok());
        sent.then(|| answered.recv().ok()).flatten()
    }

    /// The thread every tied agent is forked on. It never ends, so no agent gets SIGTERM while this process runs.
    fn spawner() -> &'static Mutex<Sender<Job>> {
        static SPAWNER: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
        SPAWNER.get_or_init(|| {
            let (jobs, queue) = channel::<Job>();
            let started = std::thread::Builder::new()
                .name("nexus-agent-spawner".into())
                .spawn(move || queue.into_iter().for_each(|job| job()));
            if let Err(error) = started {
                eprintln!("nexus-workbench: could not start the agent spawner thread: {error}");
            }
            Mutex::new(jobs)
        })
    }
}

#[cfg(test)]
#[path = "tied_spawn_tests.rs"]
mod tests;
