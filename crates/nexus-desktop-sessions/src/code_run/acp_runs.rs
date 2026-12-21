//! Run approved local ACP profiles under the Desktop account binding.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::Arc,
};

use nexus_workbench::{
    Workbench,
    acp_profile::{LocalScope, ProfileId, Profiles},
    api::StartAuthority,
    event::WbEvent,
    local_acp::{History, LocalEvent, LocalProcess, SessionIdentity, StartLocal, UNAVAILABLE, check_launch_policy},
    store::custom::{CustomEvent, CustomThread, CustomThreadStatus},
};
use tokio::{runtime::Handle, sync::broadcast::error::RecvError};
use uuid::Uuid;

use super::{CodeRunner, acp_proposals::Adapter, local_sessions::EXPIRED};
use crate::services::{browser_calls::Guard, model::title_from};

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
        AcpRunner::for_host(&self.host, &self.api, &self.runtime)
    }
}

impl super::GpuiHost {
    pub(super) fn approved_acp_profiles(&self) -> Result<serde_json::Value, String> {
        let adapter = self
            .acp_proposals
            .as_ref()
            .ok_or(nexus_workbench::local_acp::LOCAL_ONLY)?;
        let entries = adapter.with_profile_read(profile_status)?;
        Ok(serde_json::json!({"profiles": entries.into_iter().map(|entry| {
            serde_json::json!({
                "id": entry.id.to_string(), "name": entry.name,
                "launchable": entry.launchable(), "reason": entry.reason,
            })
        }).collect::<Vec<_>>() }))
    }
}

fn profile_status(owner: LocalScope, profiles: &Profiles) -> Vec<AcpProfileStatus> {
    let policy_allows_launch = check_launch_policy().is_ok();
    profiles
        .approved_profiles(owner)
        .map(|(id, profile)| {
            let reason = if !profile.environment_names().is_empty() {
                Some(ENV_UNAVAILABLE)
            } else if !policy_allows_launch {
                Some(UNAVAILABLE)
            } else {
                profiles.check_approval(id, owner).err()
            };
            AcpProfileStatus {
                id,
                name: profile.name().to_owned(),
                reason,
            }
        })
        .collect()
}

impl AcpRunner {
    pub(super) fn for_host(
        host: &super::GpuiHost,
        api: &nexus_remote::engine::Engine,
        runtime: &Handle,
    ) -> Option<Self> {
        Some(Self {
            adapter: host.acp_proposals.as_ref()?.clone(),
            wb: api.workbench().clone(),
            runtime: runtime.clone(),
        })
    }

    pub async fn profiles(&self) -> Result<Vec<AcpProfileStatus>, String> {
        let adapter = self.adapter.clone();
        nexus_task::spawn_blocking(move || adapter.with_profile_read(profile_status))
            .await
            .map_err(|_| UNAVAILABLE)?
    }

    pub async fn start(&self, profile: ProfileId, project: String, prompt: String) -> Result<String, String> {
        self.start_thread(profile, project, prompt, None, None)
            .await
            .map(|thread| thread.id)
    }

    pub(super) async fn start_thread(
        &self,
        profile: ProfileId,
        project: String,
        prompt: String,
        source: Option<StartAuthority>,
        current: Option<Guard>,
    ) -> Result<CustomThread, String> {
        let runner = self.clone();
        self.adapter
            .use_profiles(
                &self.runtime,
                |_, _| BTreeMap::new(),
                move |_, epoch, owner, profiles| {
                    require_current(current.as_ref())?;
                    if let Some(source) = &source {
                        runner.wb.check_start_scope(source)?;
                    }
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
                    let id = runner.launch(
                        epoch,
                        StartLocal::Fresh {
                            selection,
                            project_id: &project.id,
                            title: &title,
                        },
                        profiles,
                        Path::new(&project.path),
                        prompt,
                        current.as_ref(),
                    )?;
                    runner.wb.custom_acp_history().thread(&id)
                },
            )
            .await
    }

    pub async fn prompt(&self, id: String, text: String) -> Result<(), String> {
        let runner = self.clone();
        let at = nexus_workbench::now_ms();
        self.adapter
            .run_operation(&self.runtime, move |adapter, epoch, installation| {
                let history = runner.wb.custom_acp_history();
                let thread = history.thread(&id)?;
                if let CustomThreadStatus::Unsupported(_) = thread.status {
                    return Err("This version of Nexus cannot continue this session.".into());
                }
                let pending = adapter.with_runs(epoch, |runs| match runs.get(&id) {
                    Some(process) => {
                        process.prompt(text)?;
                        Ok(None)
                    }
                    None => Ok(Some(text)),
                })?;
                if let Some(text) = pending {
                    let project = runner.wb.project(&thread.project_id)?;
                    let (_, mut profiles) = adapter.open_profiles(epoch, installation, |_, _| BTreeMap::new())?;
                    runner.launch(
                        epoch,
                        StartLocal::Resume { id: &id },
                        &mut profiles,
                        Path::new(&project.path),
                        text,
                        None,
                    )?;
                }
                if let Err(error) = history.record_send(&id, at) {
                    log::warn!("Could not record the send time for local ACP session {id}: {error}");
                }
                Ok(())
            })
            .await
    }

    pub async fn events(&self, id: String) -> Result<Vec<CustomEvent>, String> {
        self.read_history(move |history| history.events(&id)).await
    }

    pub async fn threads(&self) -> Result<Vec<CustomThread>, String> {
        self.read_history(|history| history.threads()).await
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn check_sidebar_admission(&self, keep_running: &dyn Fn() -> bool) -> bool {
        self.adapter.check_sidebar_admission(keep_running)
    }

    pub(super) fn sidebar_epoch(&self, scope: &str) -> Option<Uuid> {
        self.adapter.sidebar_epoch(scope)
    }

    pub(super) async fn session_rows(&self, sidebar_epoch: Option<Uuid>) -> Result<Vec<super::LocalSession>, String> {
        let revision = *self.wb.local_acp_history_changes().borrow();
        if let Some(rows) = sidebar_epoch.and_then(|epoch| self.adapter.sidebar_rows(epoch, revision)) {
            return Ok(rows);
        }
        let wb = self.wb.clone();
        let rows = self
            .adapter
            .run_operation(&self.runtime, move |adapter, epoch, installation| {
                let threads = wb.custom_acp_history().threads()?;
                if threads.is_empty() {
                    return Ok((true, Vec::new()));
                }
                let profiles = adapter.open_profiles(epoch, installation, |_, _| BTreeMap::new());
                if let Err(error) = &profiles {
                    log::warn!("Could not read local ACP profile names: {error}");
                }
                Ok((
                    profiles.is_ok(),
                    threads
                        .into_iter()
                        .map(|thread| {
                            let mut session = super::local_session_projection::session(thread);
                            let name = match (session.identity, &profiles) {
                                (Some(SessionIdentity::Acp(id)), Ok((owner, profiles))) => {
                                    profiles.get(id, *owner).map(|saved| saved.profile().name())
                                }
                                _ => None,
                            };
                            if let Some(name) = name {
                                session.profile_name = Some(name.to_owned());
                            }
                            session
                        })
                        .collect(),
                ))
            })
            .await?;
        if let Some(epoch) = sidebar_epoch.filter(|_| rows.0) {
            self.adapter.remember_sidebar_rows(epoch, revision, &rows.1);
        }
        Ok(rows.1)
    }

    pub(super) async fn delete(&self, id: String) -> Result<(), String> {
        let runner = self.clone();
        self.adapter
            .run_operation(&self.runtime, move |adapter, epoch, _| {
                let history = runner.wb.custom_acp_history();
                history.thread(&id)?;
                if let Some(process) = adapter.with_runs(epoch, |runs| Ok(runs.remove(&id)))?
                    && let Err(error) = runner.runtime.block_on(process.stop())
                {
                    adapter.with_runs(epoch, |runs| {
                        runs.entry(id.clone()).or_insert(process);
                        Ok(())
                    })?;
                    return Err(error);
                }
                history.delete(&id)
            })
            .await
    }

    pub(super) async fn read_history<T: Send + 'static>(
        &self,
        read: impl FnOnce(History<'_>) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let wb = self.wb.clone();
        self.adapter
            .run_operation(&self.runtime, move |_, _, _| read(wb.custom_acp_history()))
            .await
    }

    pub(super) async fn update_details(
        &self,
        id: String,
        archived: Option<bool>,
        pinned: Option<bool>,
        name: Option<Option<String>>,
        title: Option<String>,
    ) -> Result<CustomThread, String> {
        let wb = self.wb.clone();
        let runtime = self.runtime.clone();
        self.adapter
            .run_operation(&self.runtime, move |adapter, epoch, _| {
                let thread = wb.custom_acp_history().update_details(
                    &id,
                    archived,
                    pinned,
                    name.as_ref().map(|name| name.as_deref()),
                    title.as_deref(),
                )?;
                if archived == Some(true)
                    && let Some(process) = adapter.with_runs(epoch, |runs| Ok(runs.remove(&id)))?
                {
                    if let Err(error) = runtime.block_on(process.stop()) {
                        log::debug!("stop archived local ACP session: {error}");
                    }
                    return wb.custom_acp_history().thread(&id);
                }
                Ok(thread)
            })
            .await
    }

    pub(super) async fn stop(&self, id: String) -> Result<(), String> {
        let runner = self.clone();
        self.adapter
            .run_operation(&self.runtime, move |adapter, epoch, _| {
                runner.wb.custom_acp_history().thread(&id)?;
                if let Some(process) = adapter.with_runs(epoch, |runs| Ok(runs.remove(&id)))? {
                    runner.runtime.block_on(process.stop())?;
                }
                Ok(())
            })
            .await
    }

    pub(super) async fn pending_approvals(&self, id: String) -> Result<Vec<String>, String> {
        self.adapter
            .run_operation(&self.runtime, move |adapter, epoch, _| {
                adapter.with_runs(epoch, |runs| {
                    let Some(process) = runs.get(&id) else {
                        return Ok(Vec::new());
                    };
                    Ok(process.pending_approvals())
                })
            })
            .await
    }

    pub async fn decide(&self, id: String, request_id: String, allow: bool) -> Result<(), String> {
        self.on_process(id, move |process| process.decide(request_id, allow))
            .await
    }

    pub async fn interrupt(&self, id: String) -> Result<(), String> {
        self.interrupt_guarded(id, Arc::new(|| true)).await
    }

    pub(super) async fn interrupt_guarded(&self, id: String, valid: Guard) -> Result<(), String> {
        let wb = self.wb.clone();
        self.adapter
            .run_operation(&self.runtime, move |adapter, epoch, _| {
                wb.custom_acp_history().thread(&id)?;
                adapter.with_runs(epoch, |runs| {
                    require_current(Some(&valid))?;
                    runs.get(&id).ok_or(NO_PROCESS)?.interrupt()
                })
            })
            .await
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
        current: Option<&Guard>,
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
                require_current(current)?;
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

fn require_current(current: Option<&Guard>) -> Result<(), String> {
    if current.is_some_and(|valid| !valid()) {
        return Err(EXPIRED.into());
    }
    Ok(())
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
pub(super) mod tests;
