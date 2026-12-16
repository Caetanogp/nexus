//! Grants on the Desktop's local ACP connection. This endpoint has no built-in session caller.

use std::{
    path::Path,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use nexus_agent_memory::{Sharing, tools as memory};
use serde_json::{Map, Value, json};
use tokio::sync::watch;
use uuid::Uuid;

mod project;
mod redaction;
use project::{BindingScope, ProjectCheck, ProjectMemory, Registrations};
pub(crate) use redaction::Stream;

use super::{GrantOwnerError, Start};
use crate::{
    Inner, Result, Store, Workbench,
    acp_profile::{ApprovalCheck, RunApproval, ToolGroup},
    orchestra::{
        self, Toolsets,
        grant::{Flight, new_token, same_token},
        http,
    },
};

pub(crate) const RESTART: &str = "Restart this local ACP session with current approval to reconnect Nexus tools.";
const MEMORY_UNAVAILABLE: &str = "Nexus memory policy is unavailable on this Desktop.";
const TOKEN_PREFIX: &str = "nexus-acp-";
const MEMORY_BUDGET: Duration = Duration::from_secs(1);
const ADMISSION_WAIT: Duration = Duration::from_millis(50);
const ADMISSION_RETRY: Duration = Duration::from_millis(5);

/// Portable profiles have no field that can enable this delivery channel.
enum ThirdPartyMcp {
    Disabled,
}

fn resolve(tools: &std::collections::BTreeSet<ToolGroup>) -> Result<Toolsets> {
    let mut selected = Toolsets {
        crew: false,
        report: false,
        browser: false,
        terminal: false,
        app: false,
        bots: false,
        memory: false,
    };
    let mut unavailable = Vec::new();
    for group in tools {
        match group {
            ToolGroup::Memory => selected.memory = true,
            ToolGroup::Subsessions => {
                unavailable.push("Subsessions require children with enforceable inherited grants.")
            }
            ToolGroup::Terminal => {
                unavailable.push("Terminal tools require a Desktop terminal bound to this local ACP run.")
            }
            ToolGroup::App => unavailable.push("App actions require a local ACP action policy and run identity."),
        }
    }
    if unavailable.is_empty() {
        Ok(selected)
    } else {
        Err(unavailable.join(" "))
    }
}

pub(crate) struct Pending {
    workbench: Weak<Inner>,
    approval: RunApproval,
    owner_epoch: u64,
    toolsets: Toolsets,
    project: ProjectMemory,
    memory: memory::Session,
    generation: Uuid,
    third_party: ThirdPartyMcp,
    stopping: watch::Receiver<bool>,
}

pub(super) enum Setup {
    Off,
    Disabled {
        paths: Registrations,
        project: Box<ProjectMemory>,
        reason: &'static str,
    },
    Granted {
        paths: Registrations,
        pending: Box<Pending>,
    },
}

impl Setup {
    pub(super) fn cwd(&self) -> Option<&Path> {
        self.binding().map(|(_, project)| project.cwd.as_path())
    }

    pub(super) fn pinned_cwd(&self) -> Option<&super::cwd::PinnedDirectory> {
        self.binding().map(|(_, project)| &project.cwd_pin)
    }

    fn binding(&self) -> Option<(&Registrations, &ProjectMemory)> {
        match self {
            Self::Off => None,
            Self::Disabled { paths, project, .. } => Some((paths, project)),
            Self::Granted { paths, pending } => Some((paths, &pending.project)),
        }
    }

    pub(super) fn revalidate(&self, wb: &Workbench, store: &Store) -> Result<()> {
        let Some((paths, project)) = self.binding() else {
            return Ok(());
        };
        if let Self::Granted { pending, .. } = self {
            let config = wb.inner.config.try_lock().map_err(|_| MEMORY_UNAVAILABLE)?;
            if !pending.matches_memory(&config) {
                return Err(MEMORY_UNAVAILABLE.into());
            }
        }
        if store.custom_project_paths()? != *paths || !project.current(store)? {
            return Err("The registered projects or memory policy changed. Start the session again.".into());
        }
        Ok(())
    }

    pub(super) fn revalidate_paths(&self) -> Result<()> {
        let Some((paths, project)) = self.binding() else {
            return Ok(());
        };
        match project.matches_paths(paths) {
            ProjectCheck::Current => (),
            ProjectCheck::Changed => {
                return Err("The registered project or worktree changed. Start the session again.".into());
            }
            ProjectCheck::Unavailable => return Err("Nexus could not check the registered projects. Try again.".into()),
            ProjectCheck::Unsupported(reason) => return Err(reason.into()),
        }
        if let Self::Granted { pending, .. } = self
            && pending
                .memory
                .store
                .enable_generation()
                .map_err(|_| MEMORY_UNAVAILABLE)?
                != Some(pending.generation)
        {
            return Err("Shared memory changed before launch. Start the session again.".into());
        }
        Ok(())
    }
}

impl Pending {
    pub(super) fn prepare(
        wb: &Workbench,
        start: &Start<'_>,
        project_id: &str,
        cwd: &Path,
        stopping: watch::Receiver<bool>,
    ) -> Result<Setup> {
        let toolsets = resolve(&start.profile.declaration().tools)?;
        if !toolsets.allows(ToolGroup::Memory) {
            return Ok(Setup::Off);
        }
        let (paths, policy) = {
            let store = wb.store();
            (
                store.custom_project_paths()?,
                store.memory_sharing_generation(project_id)?,
            )
        };
        let memory = if policy.0 == Sharing::Off {
            Err(memory::PROJECT_OFF)
        } else {
            let store = wb.config().memory.ok_or(MEMORY_UNAVAILABLE)?;
            match store.enable_generation().map_err(|_| MEMORY_UNAVAILABLE)? {
                Some(generation) => Ok((store, generation)),
                None if store.off_by_choice().map_err(|_| MEMORY_UNAVAILABLE)? => {
                    Err("Shared memory is off on this Desktop. Turn it on in Shared memory settings.")
                }
                None => return Err(MEMORY_UNAVAILABLE.into()),
            }
        };
        let scope = if memory.is_ok() {
            BindingScope::Repository
        } else {
            BindingScope::Folder
        };
        let project = ProjectMemory::bind(&paths, project_id, cwd, policy, scope)?;
        let (store, generation) = match memory {
            Ok(memory) => memory,
            Err(reason) => {
                return Ok(Setup::Disabled {
                    paths,
                    project: Box::new(project),
                    reason,
                });
            }
        };
        let approval = start.profile.run_approval()?;
        let store = store.for_enable_generation(generation);
        if !store.enabled().map_err(|_| MEMORY_UNAVAILABLE)? || store.copy_mark().is_some() {
            return Err(MEMORY_UNAVAILABLE.into());
        }
        let memory = memory::Session {
            store,
            repository: project.repository(),
            source: nexus_agent_memory::Source::Session {
                agent: start.profile.id().to_string(),
                session: String::new(),
            },
            sharing: project.sharing,
            copy: false,
        };
        Ok(Setup::Granted {
            paths,
            pending: Box::new(Self {
                workbench: Arc::downgrade(&wb.inner),
                approval,
                owner_epoch: start.owner_epoch,
                toolsets,
                project,
                memory,
                generation,
                third_party: ThirdPartyMcp::Disabled,
                stopping,
            }),
        })
    }

    fn matches_memory(&self, config: &crate::Config) -> bool {
        config
            .memory
            .as_ref()
            .is_some_and(|store| store.root() == self.memory.store.root())
    }

    pub(super) fn bind_run(&mut self, id: &str) {
        if let nexus_agent_memory::Source::Session { session, .. } = &mut self.memory.source {
            *session = id.into();
        }
    }

    pub(crate) fn activate(self) -> Result<(Bound, Vec<Value>)> {
        if *self.stopping.borrow() {
            return Err(RESTART.into());
        }
        let inner = self.workbench.upgrade().ok_or("Nexus is closing.")?;
        let timing = Workbench { inner }.config().orchestra_timing;
        let capability = Arc::new(Capability {
            run: self,
            id: uuid::Uuid::new_v4().simple().to_string(),
            token: format!("{TOKEN_PREFIX}{}", new_token()),
            revoked: AtomicBool::new(false),
            in_flight: Arc::default(),
            #[cfg(test)]
            project_check: Default::default(),
        });
        let server = http::bind_local(capability.clone(), timing)
            .map_err(|_| "Nexus could not bind the local ACP tool endpoint.")?;
        let url = format!("http://127.0.0.1:{}/mcp/{}", server.port, capability.id);
        let nexus = orchestra::acp_http_entry(url, &capability.token);
        let servers = match capability.run.third_party {
            ThirdPartyMcp::Disabled => vec![nexus],
        };
        Ok((
            Bound {
                capability,
                _server: server,
                redaction: redaction::Streams::default(),
            },
            servers,
        ))
    }
}

pub(crate) struct Bound {
    capability: Arc<Capability>,
    _server: http::Server,
    redaction: redaction::Streams,
}

impl Bound {
    pub(crate) fn revoke(&self) {
        self.capability.revoked.store(true, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn test_capability(&self) -> Arc<Capability> {
        self.capability.clone()
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        self.revoke();
    }
}

pub(crate) struct Capability {
    run: Pending,
    id: String,
    token: String,
    revoked: AtomicBool,
    in_flight: Arc<AtomicUsize>,
    #[cfg(test)]
    project_check: std::sync::Mutex<Option<ProjectCheckFixture>>,
}

#[cfg(test)]
struct ProjectCheckFixture {
    remaining: usize,
    block: Box<dyn FnOnce() + Send>,
}

pub(crate) enum Answer {
    Rpc(Value),
    Notification,
    Revoked,
    Unavailable,
    Unsupported(&'static str),
    Withheld,
}

#[derive(Clone, Copy)]
enum Access {
    Current,
    Revoked,
    Busy,
    Unsupported(&'static str),
}

impl Capability {
    pub(crate) fn active(&self) -> bool {
        !self.revoked.load(Ordering::Acquire) && !*self.run.stopping.borrow()
    }

    pub(crate) fn matches(&self, id: &str, token: &str) -> bool {
        same_token(id, &self.id) & same_token(token, &self.token)
    }

    pub(crate) fn flight(&self) -> Flight {
        Flight::enter(&self.in_flight)
    }

    pub(crate) fn answer(self: &Arc<Self>, mut message: Map<String, Value>) -> Answer {
        redaction::redact_fields(&mut message, &self.token);
        self.authorized(|| self.rpc(message))
    }

    #[cfg(test)]
    pub(crate) fn test_rpc(self: &Arc<Self>, message: Map<String, Value>) -> Answer {
        self.rpc(message)
    }

    pub(crate) fn authorized(&self, operation: impl FnOnce() -> Answer) -> Answer {
        match self.access() {
            Access::Revoked => return Answer::Revoked,
            Access::Busy => return Answer::Unavailable,
            Access::Unsupported(reason) => return Answer::Unsupported(reason),
            Access::Current => (),
        }
        let answer = operation();
        if matches!(answer, Answer::Rpc(_)) && !matches!(self.access(), Access::Current) {
            Answer::Withheld
        } else {
            answer
        }
    }

    fn access(&self) -> Access {
        let access = retry_access(ADMISSION_WAIT, || self.check_access());
        if matches!(access, Access::Revoked) {
            self.revoked.store(true, Ordering::Release);
        }
        access
    }

    fn check_access(&self) -> Access {
        self.check_access_with(|project, paths| project.matches_paths(paths))
    }

    fn check_access_with(&self, lookup: impl FnOnce(&ProjectMemory, &Registrations) -> ProjectCheck) -> Access {
        if !self.active() {
            return Access::Revoked;
        }
        let Some(inner) = self.run.workbench.upgrade() else {
            return Access::Revoked;
        };
        let wb = Workbench { inner };
        let Ok(store) = wb.reader().open_project_grant_store() else {
            return Access::Busy;
        };
        let Ok(paths) = store.custom_project_paths() else {
            return Access::Busy;
        };
        let matches = lookup(&self.run.project, &paths);
        let Ok(approval) = self.run.approval.open() else {
            return Access::Busy;
        };
        if let Err(access) = self.check_memory_interval() {
            return access;
        }

        // Both database reservations refuse contention. Release them outside the owner callback.
        // History and launch can hold the owner while entering SQLite, so owner admission must try, never wait.
        match approval.while_current(|| {
            let Ok(_project_gate) = store.reserve_project_grant() else {
                return Access::Busy;
            };
            #[cfg(test)]
            self.before_project_check();
            if !store.custom_project_paths().is_ok_and(|current| current == paths) {
                return Access::Busy;
            }
            let decision = match self.run.project.current(&store) {
                Ok(true) => match matches {
                    ProjectCheck::Current => Access::Current,
                    ProjectCheck::Changed => Access::Revoked,
                    ProjectCheck::Unavailable => Access::Busy,
                    ProjectCheck::Unsupported(reason) => Access::Unsupported(reason),
                },
                Ok(false) => Access::Revoked,
                Err(_) => Access::Busy,
            };
            // The project checks can outlast a disable and re-enable. Read the marker again
            // before the final owner check, outside the global account locks.
            if let Err(access) = self.check_memory_interval() {
                return access;
            }
            self.check_owner(&wb, decision)
        }) {
            Ok(access) => access,
            Err(ApprovalCheck::Revoked) => Access::Revoked,
            Err(ApprovalCheck::Unavailable) => Access::Busy,
        }
    }

    fn check_memory_interval(&self) -> std::result::Result<(), Access> {
        match self.run.memory.store.enable_generation() {
            Ok(Some(generation)) if generation == self.run.generation => Ok(()),
            Ok(_) => Err(Access::Revoked),
            Err(_) => Err(Access::Busy),
        }
    }

    fn check_owner(&self, wb: &Workbench, decision: Access) -> Access {
        let mut access = Access::Revoked;
        let checked = wb.inner.host.try_with_local_acp_owner(&mut |scope, owner, epoch| {
            if !self.active() || epoch != self.run.owner_epoch || !self.run.approval.matches_owner(scope, owner) {
                return;
            }
            let Ok(config) = wb.inner.config.try_lock() else {
                access = Access::Busy;
                return;
            };
            if scope == config.scope && self.run.matches_memory(&config) {
                access = decision;
            }
        });
        match checked {
            Ok(()) => access,
            Err(GrantOwnerError::Busy) => Access::Busy,
            Err(GrantOwnerError::Withdrawn) => Access::Revoked,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_stall_project_check(&self, remaining: usize, block: impl FnOnce() + Send + 'static) {
        *self.project_check.lock().expect("fixture lock") = Some(ProjectCheckFixture {
            remaining,
            block: Box::new(block),
        });
    }

    #[cfg(test)]
    fn before_project_check(&self) {
        let mut fixture = self.project_check.lock().expect("fixture lock");
        if let Some(check) = fixture.as_mut() {
            check.remaining -= 1;
            if check.remaining == 0 {
                let check = fixture.take().expect("pending project check");
                drop(fixture);
                (check.block)();
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn test_stalled_path_lookup(&self, block: impl FnOnce()) -> Answer {
        match self.check_access_with(|project, paths| {
            block();
            project.matches_paths(paths)
        }) {
            Access::Current => Answer::Rpc(json!({})),
            Access::Revoked => Answer::Revoked,
            Access::Busy => Answer::Unavailable,
            Access::Unsupported(reason) => Answer::Unsupported(reason),
        }
    }

    fn rpc(self: &Arc<Self>, message: Map<String, Value>) -> Answer {
        let id = message.get("id");
        let method = message.get("method").and_then(Value::as_str);
        let params = message.get("params").unwrap_or(&Value::Null);
        if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Answer::Rpc(http::rpc_error(id.unwrap_or(&Value::Null), -32600, "Not JSON-RPC 2.0."));
        }
        let (Some(method), Some(id)) = (method, id) else {
            return Answer::Notification;
        };
        let result = match method {
            "initialize" => http::initialized(
                params["protocolVersion"].as_str(),
                "Use the approved memory tools for explicit requests. The profile's other tools and memory are managed by the agent.",
            ),
            "ping" => json!({}),
            "tools/list" => {
                json!({"tools": orchestra::definitions(self.run.toolsets, false, crate::linked::SubsessionAgents::all())})
            }
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or_default();
                if !self.run.toolsets.allows(ToolGroup::Memory) || !memory::NAMES.contains(&name) {
                    return Answer::Rpc(http::rpc_error(id, -32602, "This tool is outside the local ACP grant."));
                }
                let capability = self.clone();
                orchestra::tools::result(
                    self.run
                        .memory
                        .call_bounded(name, &params["arguments"], MEMORY_BUDGET, move || {
                            match capability.access() {
                                Access::Current => Ok(()),
                                Access::Revoked => {
                                    Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, RESTART))
                                }
                                Access::Unsupported(reason) => {
                                    Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, reason))
                                }
                                Access::Busy => Err(std::io::Error::new(
                                    std::io::ErrorKind::WouldBlock,
                                    "The write could not be admitted.",
                                )),
                            }
                        })
                        .map_err(crate::linked::OrchError::from),
                )
            }
            _ => return Answer::Rpc(http::rpc_error(id, -32601, "Method not found.")),
        };
        Answer::Rpc(http::rpc_result(id, result))
    }
}

fn retry_access(wait: Duration, mut check: impl FnMut() -> Access) -> Access {
    let until = Instant::now() + wait;
    loop {
        let access = check();
        if !matches!(access, Access::Busy) || Instant::now() >= until {
            return access;
        }
        std::thread::sleep(ADMISSION_RETRY.min(until.saturating_duration_since(Instant::now())));
    }
}

#[cfg(test)]
#[test]
fn short_contention_rechecks_admission_and_expired_wait_returns_busy() {
    let mut checks = [Access::Busy, Access::Current].into_iter();
    let access = retry_access(Duration::from_secs(2), || checks.next().expect("check at most twice"));
    assert!(matches!(access, Access::Current));
    assert!(matches!(retry_access(Duration::ZERO, || Access::Busy), Access::Busy));
}
