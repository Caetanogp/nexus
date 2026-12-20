//! Run approved local ACP profiles under the Desktop account binding.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::Arc,
};

use nexus_workbench::{
    Workbench,
    acp_profile::{ProfileId, Profiles},
    event::WbEvent,
    local_acp::{LocalEvent, LocalProcess, SessionIdentity, StartLocal, UNAVAILABLE, launch_configured},
    store::custom::{CustomEvent, CustomThread},
};
use tokio::{runtime::Handle, sync::broadcast::error::RecvError};
use uuid::Uuid;

use super::{CodeRunner, acp_proposals::Adapter};
use crate::services::model::title_from;

pub(super) type Runs = HashMap<String, LocalProcess>;

const NO_PROCESS: &str = "This custom session has no live process.";
const ENV_UNAVAILABLE: &str = "Desktop cannot supply this profile's environment variables.";

#[derive(Debug)]
pub struct AcpProfileStatus {
    pub id: ProfileId,
    pub name: String,
    pub reason: Option<&'static str>,
}

impl AcpProfileStatus {
    pub fn launchable(&self) -> bool {
        self.reason.is_none()
    }
}

#[derive(Clone)]
pub struct AcpRunner {
    adapter: Arc<Adapter>,
    wb: Workbench,
    runtime: Handle,
}

impl CodeRunner {
    pub fn acp_runner(&self) -> Option<AcpRunner> {
        Some(AcpRunner {
            adapter: self.host.acp_proposals.as_ref()?.clone(),
            wb: self.api.workbench().clone(),
            runtime: self.runtime.clone(),
        })
    }
}

impl AcpRunner {
    pub async fn profiles(&self) -> Result<Vec<AcpProfileStatus>, String> {
        self.adapter
            .use_profiles(
                &self.runtime,
                |_, _| BTreeMap::new(),
                |_, _, owner, profiles| {
                    let entries: Vec<_> = profiles
                        .approved_profiles(owner)
                        .map(|(id, profile)| (id, profile.name().to_owned(), !profile.environment_names().is_empty()))
                        .collect();
                    Ok(entries
                        .into_iter()
                        .map(|(id, name, needs_env)| {
                            let reason = if needs_env {
                                Some(ENV_UNAVAILABLE)
                            } else if !launch_configured() {
                                Some(UNAVAILABLE)
                            } else if profiles.resolve(id, owner).is_none() {
                                Some("Review and approve this profile before launching it.")
                            } else {
                                None
                            };
                            AcpProfileStatus { id, name, reason }
                        })
                        .collect())
                },
            )
            .await
    }

    pub async fn start(&self, profile: ProfileId, project: String, prompt: String) -> Result<String, String> {
        let runner = self.clone();
        self.adapter
            .use_profiles(
                &self.runtime,
                |_, _| BTreeMap::new(),
                move |_, epoch, owner, profiles| {
                    if profiles
                        .get(profile, owner)
                        .is_some_and(|saved| !saved.profile().environment_names().is_empty())
                    {
                        return Err(ENV_UNAVAILABLE.into());
                    }
                    let project = runner.wb.project(&project)?;
                    let selection = runner
                        .wb
                        .custom_acp_history()
                        .select(SessionIdentity::Acp(profile), profiles)?;
                    let title = title_from(&prompt);
                    runner.launch(
                        epoch,
                        StartLocal::Fresh {
                            selection,
                            project_id: &project.id,
                            title: &title,
                        },
                        profiles,
                        Path::new(&project.path),
                        prompt,
                    )
                },
            )
            .await
    }

    pub async fn prompt(&self, id: String, text: String) -> Result<(), String> {
        let runner = self.clone();
        self.adapter
            .run_operation(&self.runtime, move |adapter, epoch, installation| {
                let pending = adapter.with_runs(epoch, |runs| match runs.get(&id) {
                    Some(process) => {
                        process.prompt(text)?;
                        Ok(None)
                    }
                    None => Ok(Some(text)),
                })?;
                if let Some(text) = pending {
                    let thread = runner
                        .wb
                        .custom_acp_history()
                        .threads()?
                        .into_iter()
                        .find(|thread| thread.id == id)
                        .ok_or("This custom session is unavailable.")?;
                    let project = runner.wb.project(&thread.project_id)?;
                    let (_, mut profiles) = adapter.open_profiles(epoch, installation, |_, _| BTreeMap::new())?;
                    runner.launch(
                        epoch,
                        StartLocal::Resume { id: &id },
                        &mut profiles,
                        Path::new(&project.path),
                        text,
                    )?;
                }
                Ok(())
            })
            .await
    }

    pub async fn events(&self, id: String) -> Result<Vec<CustomEvent>, String> {
        let wb = self.wb.clone();
        self.adapter
            .run_operation(&self.runtime, move |_, _, _| wb.custom_acp_history().events(&id))
            .await
    }

    pub async fn threads(&self) -> Result<Vec<CustomThread>, String> {
        let wb = self.wb.clone();
        self.adapter
            .run_operation(&self.runtime, move |_, _, _| wb.custom_acp_history().threads())
            .await
    }

    pub async fn decide(&self, id: String, request_id: String, allow: bool) -> Result<(), String> {
        self.on_process(id, move |process| process.decide(request_id, allow))
            .await
    }

    pub async fn interrupt(&self, id: String) -> Result<(), String> {
        self.on_process(id, LocalProcess::interrupt).await
    }

    async fn on_process(
        &self,
        id: String,
        action: impl FnOnce(&LocalProcess) -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        self.adapter
            .run_operation(&self.runtime, move |adapter, epoch, _| {
                adapter.with_runs(epoch, |runs| action(runs.get(&id).ok_or(NO_PROCESS)?))
            })
            .await
    }

    fn launch(
        &self,
        epoch: Uuid,
        request: StartLocal<'_>,
        profiles: &mut Profiles,
        cwd: &Path,
        prompt: String,
    ) -> Result<String, String> {
        self.runtime.block_on(async {
            let mut process = self.wb.start_local_acp(request, profiles, cwd).await?;
            if let Err(error) = wait_ready(&mut process).await {
                stop_unadmitted(&process).await;
                return Err(error);
            }
            let id = process.id().to_owned();
            let mut pending = Some(process);
            let result = self.adapter.with_runs(epoch, |runs| {
                let process = pending.as_ref().expect("pending launch");
                process.prompt(prompt)?;
                runs.insert(id.clone(), pending.take().expect("admitted launch"));
                Ok(id)
            });
            if let Some(process) = pending {
                stop_unadmitted(&process).await;
            }
            result
        })
    }
}

async fn stop_unadmitted(process: &LocalProcess) {
    if !process.is_finished()
        && let Err(error) = process.stop().await
    {
        log::debug!("local ACP launch cleanup: {error}");
    }
}

async fn wait_ready(process: &mut LocalProcess) -> Result<(), String> {
    let mut refusal = None;
    loop {
        match process.events().recv().await {
            Ok(LocalEvent::Ready { .. }) => return Ok(()),
            Ok(LocalEvent::Recorded {
                event: WbEvent::Error { text, .. },
                ..
            }) => {
                // Workbench can record a second error when it closes the failed launch.
                refusal.get_or_insert(text);
            }

            Ok(LocalEvent::Delta { .. } | LocalEvent::Recorded { .. }) => {}
            Err(RecvError::Closed) => {
                let ended = process.wait().await;
                return Err(refusal
                    .or_else(|| ended.err())
                    .unwrap_or_else(|| "The local ACP agent stopped before opening a session.".into()));
            }
            Err(RecvError::Lagged(_)) => return Err("The local ACP agent sent too many events before opening.".into()),
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "acp_runs_tests.rs"]
mod tests;
