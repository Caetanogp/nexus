//! New-session harness readiness and the native Nexus installer.
use gpui_kit::prelude::*;
use nexus_workbench::api::AgentInfo;
use nexus_workbench::event::SessionAgent;

use super::{View, Workspace};
pub(super) use nexus_desktop_new_session::harness::{RemoteHarness, install_command, offers_agent_on, readiness};

impl Workspace {
    pub(super) fn harness_machine(&self) -> Option<&str> {
        super::run_place::start_project(self).and_then(|project| project.machine.as_deref())
    }

    /// Whether a new session here can run `agent`. On a cloud or remote machine, any agent that is not `local_only`
    /// is offered even when the local OS does not run it directly (e.g. OpenCode on macOS targeting Cloud). Locally,
    /// the agent must be supported on this computer's platform.
    pub(super) fn offers_agent(&self, agent: SessionAgent) -> bool {
        offers_agent_on(agent, self.cloud_ui.on || self.harness_machine().is_some())
    }

    /// The picker follows the open session's machine, or the new session's selected project.
    pub(super) fn picker_machine(&self) -> Option<String> {
        let session = match &self.view {
            View::Code(view) => Some(
                self.code_session()
                    .and_then(|session| session.machine.clone())
                    .or_else(|| self.machine_source.machine_of(&view.id)),
            ),
            View::NewCode => None,
            _ => return None,
        };
        super::code_picker::target_machine(session.is_some(), session.flatten(), self.harness_machine())
    }

    pub(super) fn picker_harness_info(&self, agent: SessionAgent) -> Option<&AgentInfo> {
        match self.picker_machine() {
            Some(machine) => self
                .code_form
                .harness
                .as_ref()
                .filter(|snapshot| snapshot.machine == machine)
                .and_then(|snapshot| snapshot.agents.iter().find(|info| info.agent == agent)),
            None => self.code_agents.iter().find(|info| info.agent == agent),
        }
    }

    pub(super) fn picker_harness_waiting(&self) -> bool {
        self.picker_machine().is_some_and(|machine| {
            self.code_form
                .harness
                .as_ref()
                .filter(|snapshot| snapshot.machine == machine)
                .is_none_or(|snapshot| snapshot.waiting())
        })
    }

    pub(super) fn picker_harness_error(&self) -> Option<&str> {
        let machine = self.picker_machine()?;
        self.code_form
            .harness
            .as_ref()
            .filter(|snapshot| snapshot.machine == machine)
            .and_then(|snapshot| snapshot.error.as_deref())
    }

    pub(super) fn refresh_picker_harness(&mut self, cx: &mut Context<Self>) {
        self.refresh_harness_for(self.picker_machine(), cx);
    }

    pub(super) fn launch_harness_info(&self, agent: SessionAgent) -> Option<&AgentInfo> {
        if matches!(self.view, View::NewCode)
            && let Some(machine) = self.harness_machine()
        {
            return self
                .code_form
                .harness
                .as_ref()
                .filter(|snapshot| snapshot.machine == machine)
                .and_then(|snapshot| snapshot.agents.iter().find(|info| info.agent == agent));
        }
        self.code_agents.iter().find(|info| info.agent == agent)
    }

    /// A first New session starts on Claude Code. When this computer has no Claude Code but has another agent, the
    /// form takes that agent, so the first send does not stop on an install the person may not need.
    pub(super) fn default_to_installed_agent(&mut self) {
        if !matches!(self.view, View::NewCode) || self.cloud_ui.on || self.harness_machine().is_some() {
            return;
        }
        let agents = &self.code_agents;
        self.code_form.take_installed_default(|agent| {
            agents
                .iter()
                .find(|info| info.agent == agent)
                .map(|info| info.path.is_some())
        });
    }

    pub(super) fn refresh_harness(&mut self, cx: &mut Context<Self>) {
        self.refresh_harness_for(self.harness_machine().map(str::to_owned), cx);
    }

    fn refresh_harness_for(&mut self, machine: Option<String>, cx: &mut Context<Self>) {
        let Some(machine) = machine else {
            if let Some(runner) = &self.runner {
                runner.load_agents();
            } else {
                let answer = crate::code_run::read_agents();
                cx.spawn(async move |this, cx| {
                    if let Ok(agents) = answer.await {
                        let _ = this.update(cx, |this, cx| {
                            this.code_agents = agents;
                            this.default_to_installed_agent();
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
            return;
        };
        if self
            .code_form
            .harness
            .as_ref()
            .is_none_or(|snapshot| snapshot.machine != machine)
        {
            self.code_form.harness = Some(RemoteHarness {
                machine: machine.clone(),
                agents: Vec::new(),
                error: None,
                checking: false,
                check_started: None,
            });
        }
        let started = std::time::Instant::now();
        if let Some(snapshot) = self.code_form.harness.as_mut() {
            if snapshot.checking {
                return;
            }
            snapshot.checking = true;
            snapshot.check_started = Some(started);
        }
        let result = crate::code_run::read_remote_agents(machine.clone(), self.machine_source.clone());
        cx.spawn(async move |this, cx| {
            let result = result
                .await
                .unwrap_or_else(|_| Err("The server's agent check was lost.".into()));
            let _ = this.update(cx, |this, cx| {
                if let Some(snapshot) = this
                    .code_form
                    .harness
                    .as_mut()
                    .filter(|snapshot| snapshot.accepts_reply(&machine, started))
                {
                    snapshot.checking = false;
                    match result {
                        Ok(agents) => {
                            snapshot.agents = agents;
                            snapshot.error = None;
                        }
                        Err(error) => snapshot.error = Some(error),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn install_nexus_harness(&mut self, cx: &mut Context<Self>) {
        if self.code_form.installing_nexus {
            return;
        }
        self.code_form.installing_nexus = true;
        self.code_form.nexus_install_error = None;
        let result = crate::code_run::install_nexus(self.gateway.url().to_string());
        cx.spawn(async move |this, cx| {
            let result = result
                .await
                .unwrap_or_else(|_| Err("The installer stopped before it finished.".into()));
            let _ = this.update(cx, |this, cx| {
                this.code_form.installing_nexus = false;
                match result {
                    Ok(info) => {
                        this.code_agents.retain(|entry| entry.agent != info.agent);
                        this.code_agents.push(info);
                        if let Some(runner) = &this.runner {
                            runner.load_agents();
                        }
                    }
                    Err(error) => this.code_form.nexus_install_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
