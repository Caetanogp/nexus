use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
};

use tokio::sync::{broadcast, mpsc, watch};
use uuid::Uuid;

use super::LaunchRequest;
use crate::{Result, Workbench, acp_profile::Profiles, event::WbEvent};

mod approvals;
use approvals::Approvals;
#[cfg(target_os = "linux")]
mod group;

#[cfg(target_os = "linux")]
mod session;
#[cfg(target_os = "linux")]
pub(crate) use session::DispatchedApproval;

#[cfg(target_os = "linux")]
type CheckLaunchPolicy = fn() -> Result<()>;

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
struct LaunchSetup {
    check_policy: CheckLaunchPolicy,
    prepare_config: fn() -> Option<crate::agent_cli_config::EmptyConfig>,
}

#[cfg(target_os = "linux")]
static LAUNCH_SETUP: std::sync::OnceLock<LaunchSetup> = std::sync::OnceLock::new();

/// Install the Desktop launch policy and CLI config preparation. Only the first call counts.
#[cfg(target_os = "linux")]
pub fn install_launch_setup(
    check_policy: CheckLaunchPolicy,
    prepare_config: fn() -> Option<crate::agent_cli_config::EmptyConfig>,
) {
    let _ = LAUNCH_SETUP.set(LaunchSetup {
        check_policy,
        prepare_config,
    });
}

#[cfg(target_os = "linux")]
async fn prepare_launch() -> Result<(CheckLaunchPolicy, Option<crate::agent_cli_config::EmptyConfig>)> {
    let setup = *LAUNCH_SETUP.get().ok_or(super::UNAVAILABLE)?;
    nexus_task::spawn_blocking(move || {
        (setup.check_policy)()?;
        Ok((setup.check_policy, (setup.prepare_config)()))
    })
    .await
    .map_err(|error| format!("Could not prepare the local ACP agent: {error}"))?
}

/// Whether the app installed a launch policy for custom ACP.
pub fn launch_configured() -> bool {
    #[cfg(target_os = "linux")]
    return LAUNCH_SETUP.get().is_some();
    #[cfg(not(target_os = "linux"))]
    false
}

pub enum StartLocal<'a> {
    Fresh {
        selection: LaunchRequest,
        project_id: &'a str,
        title: &'a str,
    },
    Resume {
        id: &'a str,
    },
}

/// Only the local caller receives these events. The persisted events are also available in custom history.
#[derive(Clone, Debug)]
pub enum LocalEvent {
    Ready {
        native_id: String,
        model: Option<String>,
    },
    Delta {
        id: String,
        text: String,
        parent: Option<String>,
    },
    Recorded {
        seq: i64,
        event: WbEvent,
    },
}

/// Controls one live process, retaining its claim across turns.
pub struct LocalProcess {
    id: String,
    control: Control,
    events: broadcast::Receiver<LocalEvent>,
}

#[derive(Clone)]
struct Control {
    prompts: mpsc::Sender<String>,
    decisions: mpsc::Sender<Decision>,
    approvals: Arc<Approvals>,
    #[cfg(target_os = "linux")]
    memory: Option<Arc<super::memory_tools::Access>>,
    #[cfg(target_os = "linux")]
    group: group::Group,
    #[cfg(target_os = "linux")]
    mark: crate::run_mark::RunMark,
    #[cfg(all(test, target_os = "linux"))]
    spawned_pid: u32,
    stop: watch::Sender<bool>,
    interrupt: watch::Sender<()>,
    done: watch::Receiver<Option<Result<()>>>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct Decision {
    request_id: String,
    allow: bool,
}

impl LocalProcess {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Whether the process finished cleanup and released its history claim.
    pub fn is_finished(&self) -> bool {
        self.control.done.borrow().is_some()
    }

    pub fn events(&mut self) -> &mut broadcast::Receiver<LocalEvent> {
        &mut self.events
    }

    /// Admit a message to the process's bounded pending queue. Ending the process cancels pending messages.
    pub fn prompt(&self, text: String) -> Result<()> {
        if text.len() > 256 * 1024 {
            return Err("Limit the local ACP message to 256 KiB.".into());
        }
        self.send(&self.control.prompts, text)
    }

    pub fn decide(&self, request_id: String, allow: bool) -> Result<()> {
        self.control
            .approvals
            .reserve(&self.control.decisions, request_id, allow)
    }

    /// Cancel the active turn. An agent that acknowledges cancellation can begin the next turn.
    pub fn interrupt(&self) -> Result<()> {
        if *self.control.stop.borrow() {
            return Err("The local ACP process is stopping.".into());
        }
        self.control.approvals.pause();
        self.control
            .interrupt
            .send(())
            .map_err(|_| "The local ACP process ended.".into())
    }

    /// End this process and release its history claim.
    pub async fn stop(&self) -> Result<()> {
        self.control.request_stop();
        self.wait().await
    }

    pub async fn wait(&self) -> Result<()> {
        self.control.wait().await
    }

    fn send<T>(&self, queue: &mpsc::Sender<T>, item: T) -> Result<()> {
        if *self.control.stop.borrow() {
            return Err("The local ACP process is stopping.".into());
        }
        queue.try_send(item).map_err(queue_error)
    }
}

fn queue_error<T>(error: mpsc::error::TrySendError<T>) -> String {
    match error {
        mpsc::error::TrySendError::Full(_) => "The local ACP input queue is full.".into(),
        mpsc::error::TrySendError::Closed(_) => "The local ACP process ended.".into(),
    }
}

impl Control {
    fn request_stop(&self) {
        self.approvals.close();
        self.stop.send_replace(true);
    }

    #[cfg(target_os = "linux")]
    fn force_stop(&self) {
        use crate::run_mark::{RUN_VAR, end_marked};

        self.group.kill();
        end_marked(RUN_VAR, self.mark.as_str(), None);
    }

    async fn wait(&self) -> Result<()> {
        let mut done = self.done.clone();
        loop {
            if let Some(result) = done.borrow_and_update().clone() {
                return result;
            }
            done.changed()
                .await
                .map_err(|_| "The local ACP process ended without cleanup.")?;
        }
    }
}

#[derive(Default)]
pub(crate) struct Processes(Mutex<ProcessState>);

#[derive(Default)]
struct ProcessState {
    epoch: u64,
    #[cfg(target_os = "linux")]
    force_stopped: bool,
    running: HashMap<Uuid, Control>,
}

impl Processes {
    fn state(&self) -> std::sync::MutexGuard<'_, ProcessState> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn reopen_after_cancelled_update(&self) {
        #[cfg(target_os = "linux")]
        {
            self.state().force_stopped = false;
        }
    }

    fn stop_all(&self) -> Vec<Control> {
        let mut state = self.state();
        state.epoch += 1;
        let controls: Vec<_> = state.running.values().cloned().collect();
        for control in &controls {
            control.request_stop();
        }
        controls
    }
}

impl Workbench {
    #[cfg(target_os = "linux")]
    pub(crate) fn local_memory_access(&self, agent_id: &str, token: &str) -> Option<Arc<super::memory_tools::Access>> {
        if agent_id.is_empty() || token.is_empty() {
            return None;
        }
        self.inner
            .custom_processes
            .state()
            .running
            .values()
            .find_map(|control| {
                control
                    .memory
                    .as_ref()
                    .filter(|access| access.grant().matches(agent_id, token))
                    .cloned()
            })
    }

    /// Dedicated local ACP path. The reviewed profile determines which Nexus tools it can use.
    pub async fn start_local_acp(
        &self,
        request: StartLocal<'_>,
        profiles: &mut Profiles,
        cwd: &Path,
    ) -> Result<LocalProcess> {
        #[cfg(target_os = "linux")]
        return session::launch(self, request, profiles, cwd).await;
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (request, profiles, cwd);
            Err(super::UNAVAILABLE.into())
        }
    }

    /// Request shutdown without waiting for the processes to drain.
    pub fn request_stop_local_acp(&self) {
        self.inner.custom_processes.stop_all();
    }

    /// Kill any local ACP processes left at the shutdown deadline.
    pub fn force_stop_local_acp(&self) {
        #[cfg(target_os = "linux")]
        {
            let controls: Vec<_> = {
                let mut state = self.inner.custom_processes.state();
                state.force_stopped = true;
                state.running.values().cloned().collect()
            };
            for control in controls {
                control.force_stop();
            }
        }
    }

    /// Close admission in the Desktop owner callback before draining its processes.
    pub async fn drain_local_acp(&self) {
        for control in self.inner.custom_processes.stop_all() {
            if let Err(error) = control.wait().await {
                eprintln!("local ACP shutdown: {error}");
            }
        }
    }
}
