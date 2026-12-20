//! The memory tools approved for one local ACP run.

use std::sync::Arc;

use nexus_agent_memory::{Source, Store, tools};

mod current_session;
pub(super) mod project;
use project::MemoryProject;
use serde_json::Value;
use tokio::sync::watch;

use super::{Run, Start};
use crate::{
    Result, Workbench,
    acp_profile::{ApprovedProfile, RunApproval, ToolGroup},
    driver::Protocol,
    harness::local_acp::APP_HTTP,
    linked::OrchError,
    mcp_servers::{AppServers, SessionMcp},
    orchestra::{self, Grant, Toolsets},
    process::Spawn,
};

pub(crate) const TURN_OFF_TOOLS: &str = "Turn off Nexus tools for this local ACP profile.";
pub(crate) const MEMORY_UNAVAILABLE: &str = "Shared memory is unavailable for this local ACP session.";

pub(super) fn reviewed_toolsets(profile: &ApprovedProfile<'_>) -> Result<Toolsets> {
    let declaration = profile.declaration();
    if !declaration.tools_enabled {
        return Ok(Toolsets::default());
    }
    let mut memory = false;
    for group in &declaration.tools {
        match group {
            ToolGroup::Memory => memory = true,
            ToolGroup::Subsessions | ToolGroup::Terminal | ToolGroup::App => return Err(TURN_OFF_TOOLS.into()),
        }
    }
    if !memory {
        return Err(TURN_OFF_TOOLS.into());
    }
    Ok(Toolsets {
        memory,
        ..Toolsets::default()
    })
}

pub(crate) enum ToolReply {
    Answer(std::result::Result<Value, OrchError>),
    Unknown,
}

pub(crate) struct Access {
    grant: Grant,
    tool_access: orchestra::AppToolAccess,
    approval: RunApproval,
    run: Arc<Run>,
    stopping: watch::Receiver<bool>,
    store: Option<Store>,
    /// The person's store, unpinned: it carries the call's deadline and write guard to the project's notes while
    /// local memory is off.
    base: Option<Store>,
    project: MemoryProject,
    /// The synced project's memory as it stood when the run started (`project_memory_launch.rs`).
    project_memory: Option<tools::ProjectMemory>,
    source: Source,
}

impl Access {
    pub(super) fn for_run(
        wb: &Workbench,
        start: &Start<'_>,
        run: Arc<Run>,
        history: &crate::Store,
        spawn: &Spawn,
        toolsets: Toolsets,
        stopping: watch::Receiver<bool>,
    ) -> Result<Option<Self>> {
        if !toolsets.memory {
            return Ok(None);
        }
        let mut grant = Grant::new();
        let tool_access = (APP_HTTP.tool_access)(spawn);
        grant.toolsets = tool_access.restrict(toolsets);
        let config = wb.config();
        let project_id = run.project_id(history)?;
        let project_memory = crate::project_memory_launch::current(&project_id).and_then(|launch| launch.memory());
        let project = MemoryProject::resolve(history, project_id, &spawn.cwd, &config)?;
        let base = config.memory.clone();
        let store = config.memory.and_then(|store| {
            let generation = store.enable_generation().ok().flatten()?;
            store
                .copy_mark()
                .is_none()
                .then(|| store.for_enable_generation(generation))
        });
        let source = Source::Session {
            agent: crate::event::SessionAgent::Acp.as_str().into(),
            session: run.id().to_owned(),
        };
        Ok(Some(Self {
            grant,
            tool_access,
            approval: start.profile.run_approval()?,
            run,
            stopping,
            store,
            base,
            project,
            project_memory,
            source,
        }))
    }

    pub(crate) fn grant(&self) -> &Grant {
        &self.grant
    }

    pub(super) async fn attach(&self, wb: &Workbench, driver: &mut crate::acp::Driver) {
        let Ok(port) = wb.orchestra().await else {
            return;
        };
        let server = orchestra::acp_http_server(&self.grant, port);
        driver.session_mcp(SessionMcp {
            servers: vec![server],
            app_servers: AppServers {
                session_tools: Some(self.grant.toolsets),
                tool_access: self.tool_access,
                ..AppServers::default()
            },
            ..SessionMcp::default()
        });
        driver.use_app_http(&APP_HTTP);
    }

    // Keep the launch lock order: account owner, Workbench store, then approval gate.
    fn with_owner<T>(&self, wb: &Workbench, call: impl FnOnce() -> Option<T>) -> Option<T> {
        if *self.stopping.borrow() {
            return None;
        }
        wb.custom_acp_history()
            .with_dispatch_owner(&self.run, call)
            .ok()
            .flatten()
            .filter(|_| !*self.stopping.borrow())
    }

    fn with_approval<T>(&self, call: impl FnOnce() -> T) -> Option<T> {
        self.approval
            .while_current(|| {
                let stopping = *self.stopping.borrow();
                (!stopping).then(call)
            })
            .flatten()
    }

    pub(crate) fn while_current<T>(&self, wb: &Workbench, call: impl FnOnce() -> T) -> Option<T> {
        self.with_owner(wb, || self.with_approval(call))
    }

    pub(crate) fn action_definitions(&self) -> Vec<Value> {
        if self.grant.toolsets.memory {
            current_session::definitions().into()
        } else {
            Vec::new()
        }
    }

    pub(crate) fn call(&self, wb: &Workbench, name: &str, args: &Value) -> Option<ToolReply> {
        if !self.grant.toolsets.memory {
            return self.while_current(wb, || ToolReply::Unknown);
        }
        if let Some(action) = current_session::Tool::parse(name) {
            return self.with_owner(wb, || {
                let store = wb.store();
                self.with_approval(|| ToolReply::Answer(action.call(&self.run, &store, args)))
            });
        }
        if !tools::NAMES.contains(&name) {
            return self.while_current(wb, || ToolReply::Unknown);
        }
        self.with_owner(wb, || {
            let sharing = self.project.sharing(wb);
            self.with_approval(|| ToolReply::Answer(self.call_memory(sharing, name, args).map_err(Into::into)))
        })
    }

    fn call_memory(&self, sharing: Result<nexus_agent_memory::Sharing>, name: &str, args: &Value) -> Result<Value> {
        let local = self.store.as_ref().filter(|store| matches!(store.enabled(), Ok(true)));
        // Project memory doesn't follow the person's local switch: with local memory off, the tools reach only the
        // project's notes, as the MCP server's do (`tools::Session::from_mcp_env`).
        let (store, sharing) = match (local, &self.project_memory) {
            (Some(store), _) => (store.clone(), sharing?),
            (None, Some(_)) => (
                self.base.clone().ok_or(MEMORY_UNAVAILABLE)?,
                nexus_agent_memory::Sharing::Off,
            ),
            (None, None) => return Err(MEMORY_UNAVAILABLE.into()),
        };
        let stopping = self.stopping.clone();
        let approval = self.approval.clone();
        tools::Session {
            store,
            repository: self.project.repository.clone(),
            source: self.source.clone(),
            sharing,
            copy: false,
            project: self.project_memory.clone(),
        }
        .call_bounded(name, args, std::time::Duration::from_secs(1), move || {
            if *stopping.borrow() || approval.current().is_none() {
                return Err(std::io::Error::other(MEMORY_UNAVAILABLE));
            }
            Ok(())
        })
    }
}
