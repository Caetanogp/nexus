use super::*;
use crate::api::{CreateArgs, WorktreeArgs};
use crate::device_link::consent_snapshot::{Desktop, Snapshot};
use crate::event::{SessionAgent, ThreadStatus};
use crate::session_sync::Backend;
use base64::Engine as _;
use sha2::{Digest, Sha256};
use std::time::Duration;

/// How often this computer says it is here. Gateway lists a presence for 45 s, so one late heartbeat does not show it
/// offline. A refused presence waits longer each time, up to a minute: a device Gateway does not trust is refused
/// until someone approves it.
const PRESENCE_EVERY: Duration = Duration::from_secs(15);

/// The wait before the next presence, after `refused` presences in a row: 15 s, then 30 s, then a minute.
fn presence_wait(refused: u32) -> Duration {
    PRESENCE_EVERY * (1 << refused.min(2))
}

pub(super) async fn bounded<T>(f: BoxFuture<'_, Result<T>>) -> Result<T> {
    tokio::time::timeout(Duration::from_secs(5), f)
        .await
        .map_err(|_| TIMED_OUT.to_string())?
}
pub(super) fn hash(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(bytes))
}
impl Api {
    pub async fn computer_info(&self) -> Result<Info> {
        let wb = self.workbench();
        let owner = wb
            .inner
            .host
            .session_sync()
            .map(|b| b.identity().user.clone())
            .unwrap_or_default();
        let mut info = wb.store().computer_info(&wb.config().scope, &owner)?;
        if let Ok(backend) = self.computer_backend() {
            let Ok(device) = bounded(backend.computer().ok_or("Computer transport unavailable.")?.device()).await
            else {
                return Ok(info);
            };
            if !wb.sync_current(backend.as_ref()) {
                return Err("Account changed.".into());
            }
            info.available = device.trusted;
            info.scope = Some(device.scope);
            info.runner_device_id = Some(device.id);
            info.enabled = wb
                .store()
                .control_enabled_in(backend.identity(), backend.device_trust())?;
        }
        Ok(info)
    }
    pub async fn computer_name_set(&self, name: String) -> Result<Info> {
        let _ = self.computer_info().await?;
        self.workbench().store().computer_name(&name)?;
        self.computer_info().await
    }
    pub async fn local_history(&self, cursor: Option<String>, limit: Option<usize>) -> Result<HistoryPage> {
        let wb = self.workbench();
        let scope = wb.config().scope;
        let before = cursor
            .map(|c| {
                base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .decode(c)
                    .map_err(|_| "Invalid history cursor.".to_string())
                    .and_then(|b| {
                        serde_json::from_slice::<(String, i64, String)>(&b)
                            .map_err(|_| "Invalid history cursor.".into())
                    })
            })
            .transpose()?;
        if before.as_ref().is_some_and(|(s, _, _)| s != &scope) {
            return Err("History cursor belongs to another organization.".into());
        }
        let limit = limit.unwrap_or(50).clamp(1, 100);
        let ids = wb
            .store()
            .computer_history_ids(&scope, before.map(|(_, at, id)| (at, id)), limit + 1)?;
        let more = ids.len() > limit;
        let mut records = ids
            .into_iter()
            .take(limit)
            .map(|id| wb.record(&id))
            .collect::<Result<Vec<_>>>()?;
        let next_cursor = if more {
            records
                .last()
                .map(|r| {
                    serde_json::to_vec(&(scope.clone(), r.summary.updated_at, r.summary.id.clone()))
                        .map(|v| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v))
                })
                .transpose()
                .map_err(|_| "Could not encode history cursor.".to_string())?
        } else {
            None
        };
        let owner = wb
            .inner
            .host
            .session_sync()
            .map(|b| b.identity().user.clone())
            .unwrap_or_default();
        let identities = wb.store().computer_identities(
            &scope,
            &owner,
            &records.iter().map(|r| r.summary.id.clone()).collect::<Vec<_>>(),
        )?;
        for record in &mut records {
            wb.fill_live_fields(&mut record.summary);
        }
        Ok(HistoryPage {
            threads: records.into_iter().map(|r| r.summary).collect(),
            identities,
            next_cursor,
        })
    }
    pub async fn execution_identities(&self, ids: &[String]) -> Result<Vec<ExecutionIdentity>> {
        let wb = self.workbench();
        let owner = wb
            .inner
            .host
            .session_sync()
            .map(|b| b.identity().user.clone())
            .unwrap_or_default();
        wb.store().computer_identities(&wb.config().scope, &owner, ids)
    }
    pub async fn run_computer_control_until_shutdown(&self) {
        let mut stop = self.workbench().inner.session_sync_stop.subscribe();
        if *stop.borrow() {
            return;
        }
        let heartbeats = async {
            let mut marker = None;
            // A host that yields to another runner here stays out of the list, after one presence that says so.
            let mut listed = false;
            // The signed record goes out on start and when it changes, not as a heartbeat.
            let mut published: Option<(String, String, bool, String, i64)> = None;
            // Presences refused in a row: each doubles the wait, up to `PRESENCE_EVERY` times 4.
            let mut refused: u32 = 0;
            loop {
                let serving = self.workbench().inner.host.serves_computer();
                if !serving && !listed {
                    tokio::time::sleep(PRESENCE_EVERY).await;
                    continue;
                }
                if let Ok(backend) = self.computer_backend() {
                    let identity = backend.identity().clone();
                    let enabled = self.computer_enabled(backend.as_ref()).await;
                    let next = (identity.scope.clone(), identity.user.clone(), enabled);
                    let start = marker
                        .as_ref()
                        .is_none_or(|(scope, user, _)| scope != &identity.scope || user != &identity.user);
                    let generation =
                        self.workbench()
                            .store()
                            .computer_generation(&identity.scope, &identity.user, enabled, start);
                    if let Ok(generation) = generation
                        && let Ok(mut info) = self.computer_info().await
                    {
                        info.generation = generation;
                        let record = (
                            identity.scope.clone(),
                            identity.user.clone(),
                            enabled,
                            info.name.clone(),
                            generation,
                        );
                        if published.as_ref() != Some(&record)
                            && self.workbench().sync_current(backend.as_ref())
                            && let Some(transport) = backend.computer()
                        {
                            let mut sent = bounded(transport.presence(info.clone(), enabled)).await;
                            let new_id = sent
                                .as_ref()
                                .is_err_and(|e| e == BINDING_CHANGED)
                                .then(|| self.workbench().store().computer_new_id().ok())
                                .flatten();
                            if let Some(id) = new_id {
                                eprintln!(
                                    "nexus-workbench: this computer's id belongs to an earlier device key; it now \
                                     publishes under a new id"
                                );
                                info.computer_id = id;
                                sent = bounded(transport.presence(info, enabled)).await;
                            }
                            if sent.is_ok() {
                                listed = serving;
                                published = Some(record);
                                refused = 0;
                            } else {
                                refused = refused.saturating_add(1);
                            }
                            // Kept for the Devices page: why the phone can't see this computer, or sees it off.
                            self.workbench().note_presence(&identity, sent.map(|()| enabled));
                            marker = Some(next);
                        }
                    }
                } else {
                    marker = None;
                }
                tokio::time::sleep(presence_wait(refused)).await;
            }
        };
        let pairings = async {
            loop {
                self.publish_pairings().await;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        };
        let link = async {
            self.run_device_link_until_shutdown().await;
            std::future::pending::<()>().await
        };
        tokio::select! {_=stop.changed()=>{},_=heartbeats=>{},_=pairings=>{},_=link=>{}}
    }
    /// Whether Remote control is on here. The policy check is the one Phone control and the device link use: a brief
    /// read failure keeps the last policy read, so a network blip neither turns Remote control off nor moves its
    /// generation (each change of `enabled` does), which would refuse every request a phone has on its way.
    pub(super) async fn computer_enabled(&self, backend: &dyn Backend) -> bool {
        let wb = self.workbench();
        wb.sync_current(backend)
            && wb.inner.host.serves_computer()
            && wb
                .store()
                .control_enabled_in(backend.identity(), backend.device_trust())
                .unwrap_or(false)
            && wb.control_policy_allows(backend).await
    }
    /// [`Self::computer_enabled`] for the computer a request is for: the desktop app's (`desktop`) takes its switch from
    /// the consent it wrote, and the policy check is this computer's.
    pub(super) async fn computer_enabled_for(&self, backend: &dyn Backend, desktop: Option<&Desktop>) -> bool {
        let Some(desktop) = desktop else {
            return self.computer_enabled(backend).await;
        };
        let wb = self.workbench();
        wb.sync_current(backend)
            && wb.inner.host.serves_computer()
            && desktop
                .consent(backend.identity())
                .is_some_and(|consent| consent.enabled)
            && wb.control_policy_allows(backend).await
    }
    /// Sends the decisions on phones' pairing that wait. A local read when none waits.
    pub(crate) async fn publish_pairings(&self) {
        let Ok(backend) = self.computer_backend() else { return };
        let wb = self.workbench();
        let identity = backend.identity().clone();
        let decisions = wb.store().phone_pairing_outbox(&identity.scope, &identity.user);
        if let Ok(decisions) = decisions {
            // The first failure is kept for the Devices page, and logged when it changes.
            let mut failure = None;
            for decision in decisions {
                let cancelled = decision.state == "cancelled";
                if let Err(error) = self.publish_phone_pairing(backend.as_ref(), decision).await {
                    failure.get_or_insert(crate::session_sync::control::PairingFailure {
                        identity: identity.clone(),
                        error,
                        cancelled,
                    });
                }
            }
            wb.note_pairing_send(&identity, failure);
        }
    }

    /// The outcome of a reserved request from the device link: refused when this computer stopped taking requests, it
    /// expired, or its sender may not control this computer; else it runs. For the desktop app's computer, its consent
    /// says ([`RequestTarget::desktop`]).
    pub(super) async fn answer_request(&self, backend: &Arc<dyn Backend>, info: &Info, request: Request) -> Outcome {
        let wb = self.workbench();
        let identity = backend.identity().clone();
        let target = request.target.clone();
        let desktop = target.desktop.as_ref();
        if target.expires_at <= crate::now_ms() || !self.computer_enabled_for(backend.as_ref(), desktop).await {
            Outcome::Refused {
                code: "unavailable".into(),
                message: "This computer is no longer accepting new sessions.".into(),
            }
        } else if !wb
            .request_sender_allowed(&identity, backend.device_trust(), &target.sender, desktop)
            .unwrap_or(false)
        {
            // The desktop app's computer is the desktop's to allow: its request would be in this store, which the
            // desktop app never reads.
            if desktop.is_some() {
                return Outcome::Refused {
                    code: "not_allowed".into(),
                    message: "Allow this device in the Nexus desktop app on this computer first.".into(),
                };
            }
            wb.control_asked(backend.as_ref(), &target.sender, None);
            Outcome::Refused {
                code: "not_allowed".into(),
                message: "Allow this device on the computer first: it asks you there now.".into(),
            }
        } else {
            // The request's sender verified: its signature, or the link's identity step.
            wb.note_control_use(&identity, &target.sender, None);
            let outcome = self.execute_computer(backend, info, request).await;
            // A session it started names its sender too. The store's guard is let go before it is taken again.
            let created = match &outcome {
                Outcome::Created { thread_id, .. } => wb.store().control_by_sync(&identity, thread_id),
                _ => Ok(None),
            };
            if let Ok(Some(created)) = created {
                wb.note_control_use(&identity, &target.sender, Some(&created.local));
            }
            outcome
        }
    }

    pub(super) fn recovered_computer_result(&self, target: &RequestTarget) -> Outcome {
        let wb = self.workbench();
        if target.creation_hash.is_none() {
            return Outcome::Uncertain { thread_id: None };
        }
        let Ok(id) = crate::creation_thread_id(&target.id) else {
            return Outcome::Uncertain { thread_id: None };
        };
        let Some(backend) = wb.inner.host.session_sync() else {
            return Outcome::Uncertain { thread_id: None };
        };
        let stored = wb
            .store()
            .sync_target(&id)
            .ok()
            .flatten()
            .filter(|t| t.identity == *backend.identity());
        match (stored, wb.record(&id)) {
            (Some(stored), Ok(record)) if target.creation_hash.as_ref() == observed_creation(wb, &record).as_ref() => {
                Outcome::Created {
                    thread_id: stored.sync_id,
                    origin: wb
                        .store()
                        .session_origin(
                            &crate::session_sync::Identity {
                                scope: record.scope.clone(),
                                user: backend.identity().user.clone(),
                            },
                            &id,
                        )
                        .unwrap_or(Origin::Unknown),
                    launch: launch(record.summary.status),
                }
            }
            _ => Outcome::Uncertain { thread_id: None },
        }
    }
    pub(super) async fn execute_computer(
        &self,
        backend: &Arc<dyn Backend>,
        _info: &Info,
        mut request: Request,
    ) -> Outcome {
        // The desktop app's projects, when the request is for its computer: no consent to read, no request.
        let consent = match &request.target.desktop {
            Some(desktop) => match desktop.consent(backend.identity()) {
                Some(consent) => Some(consent),
                None => return refused(),
            },
            None => None,
        };
        let consent = consent.as_ref();
        match request.operation {
            Operation::DescribeProjects => match self.phone_projects(backend.as_ref(), consent).await {
                Ok((projects, agents)) => {
                    let guard = crate::CreationGuard::of_request(backend.identity(), &request.target, None);
                    if self.workbench().check_creation_admission(Some(&guard)).await.is_err() {
                        return refused();
                    }
                    Outcome::Projects {
                        projects,
                        agents: Some(agents),
                    }
                }
                Err(_) => refused(),
            },
            Operation::DescribeBranches { project_id, revision } => {
                let Ok((projects, agents)) = self.phone_projects(backend.as_ref(), consent).await else {
                    return refused();
                };
                if !projects
                    .iter()
                    .any(|project| project.id == project_id && project.revision == revision)
                {
                    return Outcome::ChoicesChanged {
                        projects,
                        agents: Some(agents),
                    };
                }
                let branches = match self.phone_branch_bases(&project_id, consent).await {
                    Ok(branches) => branches,
                    Err(outcome) => return *outcome,
                };
                let guard = crate::CreationGuard::of_request(backend.identity(), &request.target, None);
                if self.workbench().check_creation_admission(Some(&guard)).await.is_err() {
                    return refused();
                }
                Outcome::Branches {
                    project_id,
                    revision,
                    branches,
                }
            }
            Operation::DescribeHandoff { thread_id } => self
                .phone_handoff_choices(backend.as_ref(), &request.target, &thread_id, consent)
                .await
                .unwrap_or_else(|_| refused()),
            Operation::StartSession {
                project_id,
                revision,
                text,
                selection,
                base_branch,
                handoff,
            } => {
                if text.trim().is_empty() || text.len() > 48 * 1024 {
                    return refused();
                }
                let Ok((projects, agents)) = self.phone_projects(backend.as_ref(), consent).await else {
                    return refused();
                };
                let Some(choice) = projects.iter().find(|p| p.id == project_id) else {
                    return Outcome::ChoicesChanged {
                        projects,
                        agents: Some(agents),
                    };
                };
                if choice.revision != revision {
                    return Outcome::ChoicesChanged {
                        projects,
                        agents: Some(agents),
                    };
                }
                let agent = if let Some(handoff) = &handoff {
                    let Ok(source) = self.owned_session_target(backend.as_ref(), &handoff.source_thread_id) else {
                        return refused();
                    };
                    let Ok(record) = self.workbench().record(&source.local) else {
                        return refused();
                    };
                    if self.phone_project_id(&record.summary.project_id, consent).as_deref() != Some(&project_id)
                        || record.summary.agent == handoff.agent
                        || !super::settings::phone_offers(handoff.agent)
                        || selection.is_none()
                    {
                        return Outcome::Refused {
                            code: "handoff_unavailable".into(),
                            message: "Choose another available agent in the source project.".into(),
                        };
                    }
                    handoff.agent
                } else {
                    let Some(agent) =
                        SessionAgent::parse(&choice.settings.agent).filter(|a| super::settings::phone_offers(*a))
                    else {
                        return refused();
                    };
                    agent
                };
                if selection
                    .as_ref()
                    .is_some_and(|s| !super::settings::accepts(&agents, agent, s))
                {
                    return Outcome::ChoicesChanged {
                        projects,
                        agents: Some(agents),
                    };
                }
                if request.target.expires_at <= crate::now_ms()
                    || !self
                        .computer_enabled_for(backend.as_ref(), request.target.desktop.as_ref())
                        .await
                {
                    return refused();
                }
                let s = &choice.settings;
                let worktree = if handoff.is_some() {
                    match self.phone_branch_bases(&project_id, consent).await {
                        Ok(branches) if !branches.is_empty() => Some(WorktreeArgs::default()),
                        Err(outcome) => return *outcome,
                        Ok(_) => return refused(),
                    }
                } else if let Some(base) = base_branch {
                    match self.phone_branch_bases(&project_id, consent).await {
                        Ok(branches) => match branch_worktree(&branches, base) {
                            Some(worktree) => Some(worktree),
                            None => {
                                return Outcome::Refused {
                                    code: "branch_changed".into(),
                                    message: "This branch changed on the computer. Refresh branches before starting."
                                        .into(),
                                };
                            }
                        },
                        Err(outcome) => return *outcome,
                    }
                } else {
                    (s.workspace == "worktree").then(WorktreeArgs::default)
                };
                // The desktop's project runs in this computer's project in the same folder.
                let project_id = match consent.map(|consent| consent.project(&project_id)) {
                    None => project_id,
                    Some(Some(project)) => match self.desktop_project(project) {
                        Ok(local) => local,
                        Err(_) => return refused(),
                    },
                    Some(None) => return refused(),
                };
                let args = CreateArgs {
                    provider: None,
                    request_id: Some(request.target.id.clone()),
                    project_id,
                    agent: agent.as_str().into(),
                    model: selection
                        .as_ref()
                        .map(|v| v.model.clone())
                        .unwrap_or_else(|| s.model.clone()),
                    permission_mode: s.permission_mode.clone(),
                    effort: selection
                        .as_ref()
                        .map(|v| v.effort.map(|e| e.as_str().to_string()))
                        .unwrap_or_else(|| s.effort.clone()),
                    via: selection
                        .as_ref()
                        .map(|v| v.via.as_str().to_string())
                        .unwrap_or_else(|| s.via.clone()),
                    text,
                    images: vec![],
                    files: vec![],
                    worktree,
                    orchestration: None,
                    name: None,
                    fast: None,
                };
                let local = match crate::creation_thread_id(&request.target.id) {
                    Ok(id) => id,
                    Err(_) => return refused(),
                };
                if self.workbench().has_thread(&local) {
                    return Outcome::Refused {
                        code: "creation_conflict".into(),
                        message: "This creation ID already belongs to a session. Refresh and try a new start.".into(),
                    };
                }
                // Kept before its first launch, which reads the desktop's Claude trust answer for it.
                if let Some(desktop) = &request.target.desktop
                    && self
                        .workbench()
                        .store()
                        .mark_desktop_session(&local, &desktop.computer_id)
                        .is_err()
                {
                    return refused();
                }
                request.target.creation_hash = Some(creation_hash(&args));
                if self
                    .workbench()
                    .store()
                    .computer_creation(&backend.identity().scope, &backend.identity().user, &request.target)
                    .is_err()
                {
                    return Outcome::Uncertain { thread_id: None };
                }
                match self
                    .thread_create_scoped(args, backend.identity(), &request.target, selection.map(|s| (agent, s)))
                    .await
                {
                    Ok(record) => {
                        if !self.workbench().sync_current(backend.as_ref()) {
                            return Outcome::Uncertain { thread_id: None };
                        }
                        let sync = self
                            .workbench()
                            .store()
                            .sync_target(&record.id)
                            .ok()
                            .flatten()
                            .filter(|t| t.identity == *backend.identity());
                        match sync {
                            Some(t) => Outcome::Created {
                                thread_id: t.sync_id,
                                origin: self
                                    .workbench()
                                    .store()
                                    .session_origin(backend.identity(), &record.id)
                                    .unwrap_or(Origin::Unknown),
                                launch: launch(record.status),
                            },
                            None => Outcome::Uncertain { thread_id: None },
                        }
                    }
                    Err(_) => self.recovered_computer_result(&request.target),
                }
            }
            Operation::DescribeSession { thread_id } => self
                .session_operation(backend.as_ref(), &request.target, &thread_id, None)
                .await
                .unwrap_or_else(|_| refused()),
            Operation::ReadSessionChanges { thread_id } => self
                .session_changes(backend.as_ref(), &request.target, &thread_id)
                .await
                .unwrap_or_else(|_| refused()),
            Operation::CompactSession { thread_id } => self
                .compact_operation(backend.as_ref(), &request.target, &thread_id)
                .await
                .unwrap_or_else(|_| refused()),
            Operation::UpdateSession {
                thread_id,
                revision,
                settings,
            } => self
                .session_operation(
                    backend.as_ref(),
                    &request.target,
                    &thread_id,
                    Some((revision, settings)),
                )
                .await
                .unwrap_or_else(|_| refused()),
        }
    }
    async fn phone_handoff_choices(
        &self,
        backend: &dyn Backend,
        request: &RequestTarget,
        thread_id: &str,
        consent: Option<&Snapshot>,
    ) -> Result<Outcome> {
        let source = self.owned_session_target(backend, thread_id)?;
        let record = self.workbench().record(&source.local)?;
        let (projects, agents) = self.phone_projects(backend, consent).await?;
        let source_project = self.phone_project_id(&record.summary.project_id, consent);
        let project = projects
            .into_iter()
            .find(|project| Some(&project.id) == source_project.as_ref())
            .ok_or("The source project is not available for phone sessions.")?;
        if !matches!(self.phone_branch_bases(&project.id, consent).await, Ok(branches) if !branches.is_empty()) {
            return Ok(Outcome::Refused {
                code: "handoff_worktree_unavailable".into(),
                message: "This project needs an available Git worktree before you can continue in another agent."
                    .into(),
            });
        }
        let guard = crate::CreationGuard::of_request(backend.identity(), request, None);
        self.workbench().check_creation_admission(Some(&guard)).await?;
        self.owned_session_target(backend, thread_id)?;
        let agents = agents
            .into_iter()
            .filter(|entry| entry.agent != record.summary.agent)
            .filter_map(|mut entry| {
                entry.routes.retain(|route| route.state == Availability::Usable);
                (!entry.routes.is_empty()).then_some(entry)
            })
            .collect();
        Ok(Outcome::HandoffChoices {
            thread_id: thread_id.into(),
            project: Box::new(project),
            agents,
        })
    }

    /// The id a phone names this computer's project `local` by: its own, or the desktop's project in the same folder.
    fn phone_project_id(&self, local: &str, consent: Option<&Snapshot>) -> Option<String> {
        let Some(consent) = consent else {
            return Some(local.to_string());
        };
        let path = self.workbench().project(local).ok()?.path;
        consent
            .projects
            .iter()
            .find(|project| project.path == path)
            .map(|project| project.id.clone())
    }

    /// This computer's project in the desktop's project's folder. A folder that is none of its projects is added, and
    /// is not trusted: the desktop's answer stands for it (`Workbench::desktop_trust`).
    fn desktop_project(&self, project: &crate::device_link::consent_snapshot::Project) -> Result<String> {
        let wb = self.workbench();
        if let Some(local) = wb.projects()?.into_iter().find(|local| local.path == project.path) {
            return Ok(local.id);
        }
        Ok(wb.add_project(std::path::Path::new(&project.path))?.id)
    }

    async fn phone_branch_bases(
        &self,
        project_id: &str,
        consent: Option<&Snapshot>,
    ) -> std::result::Result<Vec<String>, Box<Outcome>> {
        if self.workbench().config().worktrees.is_none() {
            return Err(Box::new(Outcome::Refused {
                code: "branches_unavailable".into(),
                message: "Worktrees are unavailable on this computer.".into(),
            }));
        }
        let bases = match consent {
            None => self.worktree_bases(project_id).await,
            Some(consent) => match consent.project(project_id) {
                Some(project) => {
                    let path = std::path::PathBuf::from(&project.path);
                    tokio::task::spawn_blocking(move || crate::git::worktree_bases(&path))
                        .await
                        .map_err(|error| error.to_string())
                        .and_then(|bases| bases)
                }
                None => Err("That project is no longer open.".into()),
            },
        };
        bases
            .map(|branches| {
                branches
                    .into_iter()
                    .filter(|branch| valid_base_branch(branch))
                    .collect()
            })
            .map_err(|_| {
                Box::new(Outcome::Refused {
                    code: "branches_unavailable".into(),
                    message: "Choose a Git project on this computer to start from a branch.".into(),
                })
            })
    }
}
fn refused() -> Outcome {
    Outcome::Refused {
        code: "unavailable".into(),
        message: "This computer cannot complete that request. Refresh the choices or check Nexus on the computer."
            .into(),
    }
}
fn launch(status: ThreadStatus) -> String {
    match status {
        ThreadStatus::Running => "running",
        ThreadStatus::Error => "error",
        ThreadStatus::Interrupted => "interrupted",
        ThreadStatus::Idle => "idle",
        _ => "starting",
    }
    .into()
}

fn branch_worktree(branches: &[String], base: String) -> Option<WorktreeArgs> {
    if !valid_base_branch(&base) || !branches.contains(&base) {
        return None;
    }
    // An explicit base always creates a new worktree. Never switch or clean the project's current checkout.
    Some(WorktreeArgs {
        base: Some(base),
        ..WorktreeArgs::default()
    })
}

fn creation_hash(args: &CreateArgs) -> String {
    hash(
        &serde_json::to_vec(&(
            &args.project_id,
            &args.agent,
            &args.model,
            &args.via,
            &args.permission_mode,
            &args.effort,
            args.worktree.is_some(),
            args.text.trim_end(),
        ))
        .unwrap_or_default(),
    )
}
fn observed_creation(wb: &crate::Workbench, r: &crate::store::ThreadRecord) -> Option<String> {
    let text = wb
        .reader()
        .events_after(&r.summary.id, 0)
        .ok()?
        .into_iter()
        .find_map(|e| match e.event {
            crate::event::WbEvent::User { text, .. } => Some(text),
            _ => None,
        })?;
    Some(hash(
        &serde_json::to_vec(&(
            &r.summary.project_id,
            r.summary.agent.as_str(),
            &r.summary.model,
            r.summary.via.as_str(),
            r.summary.permission_mode.as_str(),
            r.summary.effort.map(|e| e.as_str()),
            r.summary.worktree.is_some(),
            text.trim_end(),
        ))
        .ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_refused_presence_waits_longer_up_to_a_minute() {
        let waits: Vec<u64> = (0..6).map(|refused| presence_wait(refused).as_secs()).collect();
        assert_eq!(waits, [15, 30, 60, 60, 60, 60]);
    }

    fn git(repo: &Path, args: &[&str]) {
        let result = crate::process::command("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            result.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    #[test]
    fn phone_branch_starts_a_new_worktree_with_the_selected_base_and_keeps_dirty_files() {
        let temp = std::env::temp_dir().join(format!("nexus-mobile-branch-{}", uuid::Uuid::new_v4()));
        let repo = temp.join("project");
        let worktree = temp.join("session");
        std::fs::create_dir_all(&repo).expect("repository directory");
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.name", "Branch Test"]);
        git(&repo, &["config", "user.email", "branch@example.invalid"]);
        git(&repo, &["config", "commit.gpgsign", "false"]);
        let source = repo.join("notes.txt");
        std::fs::write(&source, "Main\n").expect("main file");
        git(&repo, &["add", "notes.txt"]);
        git(&repo, &["commit", "-m", "main"]);
        git(&repo, &["switch", "-c", "topic"]);
        std::fs::write(&source, "Topic\n").expect("topic file");
        git(&repo, &["commit", "-am", "topic"]);
        git(&repo, &["switch", "main"]);
        std::fs::write(&source, "Unsaved edits\n").expect("dirty file");
        std::fs::write(repo.join("draft.txt"), "Untracked\n").expect("untracked file");

        let branches = crate::git::worktree_bases(&repo).expect("worktree bases");
        let settings = branch_worktree(&branches, "topic".into()).expect("selected branch");
        crate::git::add_worktree(
            &repo,
            &worktree,
            "mobile-session",
            settings.base.as_deref().expect("worktree base"),
        )
        .expect("new worktree");

        assert_eq!(crate::git::branch(&repo).as_deref(), Some("main"));
        assert_eq!(
            std::fs::read_to_string(source).expect("current checkout"),
            "Unsaved edits\n"
        );
        assert!(repo.join("draft.txt").exists());
        assert!(crate::git::is_worktree(&worktree));
        assert_eq!(
            std::fs::read_to_string(worktree.join("notes.txt")).expect("session checkout"),
            "Topic\n"
        );
        std::fs::remove_dir_all(temp).expect("remove test repository");
    }

    #[test]
    fn phone_branch_refuses_a_missing_base_without_a_folder_fallback() {
        assert!(branch_worktree(&["main".into()], "gone".into()).is_none());
    }
}
