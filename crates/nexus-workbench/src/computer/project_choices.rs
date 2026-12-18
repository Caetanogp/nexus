//! The projects a phone may start a session in, and how each starts: from the project's stored defaults, its last
//! session here, and this computer's agents and billing. On the desktop app's computer (`nexus devices serve` while the
//! app is away), the projects and their defaults are the desktop's consent's, and the agents and billing this
//! computer's.

use std::path::Path;

use super::worker::hash;
use super::*;
use crate::device_link::consent_snapshot::Snapshot;
use crate::event::{PermissionMode, Project, SessionAgent, Via};
use crate::session_sync::Backend;
use crate::store::ThreadRecord;

/// One project as a phone's choice reads it.
struct Offered {
    /// The id the phone names it by.
    id: String,
    name: String,
    path: String,
    branch: Option<String>,
    /// Its stored start defaults (`Store::project_defaults`).
    defaults: Option<String>,
    /// This computer's project in that folder: its last session gives the rest.
    local: Option<String>,
}

/// What each project's choice reads from this computer.
struct Here<'a> {
    installed: &'a [crate::api::AgentInfo],
    subscriptions: bool,
    native: &'a settings::NativeChoices,
    subsessions: bool,
}

impl Api {
    /// The projects a phone may start in, and every agent's choices here. `consent`: the desktop app's computer's.
    pub(super) async fn phone_projects(
        &self,
        backend: &dyn Backend,
        consent: Option<&Snapshot>,
    ) -> Result<(Vec<ProjectChoice>, Vec<AgentChoices>)> {
        let overview = self.overview().await?;
        let native = self.execution_choices(None).await?;
        if !self.workbench().sync_current(backend) {
            return Err("Account changed.".into());
        }
        let wb = self.workbench();
        let offered = match consent {
            Some(consent) => desktop_offered(&overview.projects, consent),
            None => {
                let mut offered = Vec::new();
                for project in overview.projects.iter().filter(|p| !p.archived).take(100) {
                    offered.push(Offered {
                        id: project.id.clone(),
                        name: project.name.clone(),
                        path: project.path.clone(),
                        branch: project.branch.clone(),
                        defaults: wb.store().project_defaults(&project.id)?,
                        local: Some(project.id.clone()),
                    });
                }
                offered
            }
        };
        let here = Here {
            installed: &overview.agents,
            subscriptions: overview.agent_subscriptions,
            native: &native,
            subsessions: wb.config().subsessions,
        };
        let identity = backend.identity();
        let mut choices = Vec::new();
        for project in offered {
            let prior = match &project.local {
                Some(local) => wb.store().computer_prior(&identity.scope, &identity.user, local)?,
                None => None,
            };
            if let Some(choice) = choice(&here, project, prior.as_ref())? {
                choices.push(choice);
            }
        }
        Ok((choices, native.agents))
    }
}

/// The desktop's projects, each with this computer's project in the same folder when there is one (`local`). Its
/// branch is that project's, or git's.
fn desktop_offered(local: &[Project], consent: &Snapshot) -> Vec<Offered> {
    consent
        .projects
        .iter()
        .map(|project| {
            let here = local.iter().find(|local| local.path == project.path);
            Offered {
                id: project.id.clone(),
                name: project.name.clone(),
                path: project.path.clone(),
                branch: match here {
                    Some(here) => here.branch.clone(),
                    None => crate::git::branch(Path::new(&project.path)),
                },
                defaults: project.defaults.clone(),
                local: here.map(|here| here.id.clone()),
            }
        })
        .collect()
}

/// The phone's choice for `project`, from `prior`, its last session here. None when a phone may not start there: its
/// launch agent is unknown, or not installed here.
fn choice(here: &Here, project: Offered, prior: Option<&ThreadRecord>) -> Result<Option<ProjectChoice>> {
    let Some(defaults) = crate::project_defaults::phone_defaults(project.defaults) else {
        return Ok(None);
    };
    // An agent the phone can't start is no project's choice there: the next, else Claude Code.
    let offered = |agent: &SessionAgent| settings::phone_offers(*agent);
    let agent = defaults
        .agent
        .filter(offered)
        .or_else(|| prior.map(|p| p.summary.agent).filter(offered))
        .unwrap_or(SessionAgent::Claude);
    if !here.installed.iter().any(|a| a.agent == agent && a.path.is_some()) {
        return Ok(None);
    }
    let previous = prior.filter(|p| p.summary.agent == agent);
    let model = if defaults.agent == Some(agent) {
        defaults.model.clone()
    } else {
        previous.and_then(|p| p.summary.model.clone())
    };
    let via = previous
        .map(|p| p.summary.via)
        .filter(|v| *v != Via::Subscription || here.subscriptions)
        .unwrap_or(Via::Nexus);
    let start = StartSettings {
        agent: agent.as_str().into(),
        model: model.clone(),
        via: via.as_str().into(),
        permission_mode: defaults.mode.unwrap_or(PermissionMode::Default).as_str().into(),
        effort: previous
            .filter(|p| p.summary.model == model)
            .and_then(|p| p.summary.effort)
            .map(|e| e.as_str().into()),
        workspace: match defaults.workspace {
            Some(crate::project_defaults::Workspace::Worktree) if project.branch.is_some() => "worktree",
            _ => "folder",
        }
        .into(),
    };
    let agents = &here.native.agents;
    let route = agents.iter().find(|a| a.agent == agent).and_then(|a| {
        a.routes.iter().find(|r| {
            r.via == via
                && if via == Via::Nexus {
                    r.payer == BillingPayer::Gateway
                } else {
                    match here.native.logins.iter().find(|(a, _)| *a == agent).map(|(_, l)| l) {
                        Some(nexus_client::local_agents::Login::Plan) => r.payer == BillingPayer::Plan,
                        Some(nexus_client::local_agents::Login::ApiKey) => r.payer == BillingPayer::ApiKey,
                        _ => false,
                    }
                }
        })
    });
    let payer = Some(
        route
            .map(|r| Payer {
                kind: match r.payer {
                    BillingPayer::Plan => PayerKind::Plan,
                    BillingPayer::ApiKey => PayerKind::ApiKey,
                    BillingPayer::Gateway => PayerKind::Gateway,
                },
                label: r.label.clone(),
                detail: r.detail.clone(),
            })
            .unwrap_or(Payer {
                kind: PayerKind::Unknown,
                label: "Payer could not be verified".into(),
                detail: Some("Check this agent's billing on the computer.".into()),
            }),
    );
    let revision = hash(
        &serde_json::to_vec(&(
            &project.id,
            &project.path,
            &start,
            // What a start from here gets: `CreateArgs::orchestration` is None, so the computer's switch.
            here.subsessions,
            agents,
            &payer,
        ))
        .map_err(|_| "Could not read project choices.")?,
    );
    Ok(Some(ProjectChoice {
        id: project.id,
        name: project.name,
        location_hint: Path::new(&project.path)
            .file_name()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        revision,
        settings: start,
        payer,
    }))
}
