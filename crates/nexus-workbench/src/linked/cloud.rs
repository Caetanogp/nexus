//! Cloud children: a subsession that runs on a cloud machine instead of in a local worktree. Gateway runs it as a
//! session of its own (`/v1/sessions`), started with the parent as its `startedBy`, so Gateway holds the tree's depth
//! and fan-out limits across machines. This computer keeps one row per cloud child ([`CloudChild`]): its parent, the
//! key it was started with, and what the parent asked for. Its state lives in Gateway and is read there.
//!
//! [`ChildTransport`] names where a child runs. [`Workbench::start_child_on`] starts one on either transport: the local
//! one is [`Workbench::start_child`], unchanged. The Gateway one needs the host's [`CloudSessions`]: with none, the
//! start is refused.

use futures::future::BoxFuture;
use nexus_client::sessions;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{MAX_CLOUD_PROMPT, MAX_KEY, MAX_TITLE, OrchCode, OrchError, StartChild, refuse};
use crate::PermissionMode;
use crate::event::SessionAgent;
use crate::project_lookup::github_repo;
use crate::store::ThreadRecord;
use crate::{Workbench, now_ms, title_of};

pub mod history;
mod ops;
pub mod placement;
pub mod words;

pub use placement::{Location, Placement};

/// Where a child runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChildTransport {
    /// A worktree of its project on this computer.
    #[default]
    Local,
    /// A cloud machine, through Gateway's `/v1/sessions`. `cloud` on the wire, as the tools name it.
    #[serde(rename = "cloud")]
    Gateway,
}

/// A child that Gateway runs, as this computer keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct CloudChild {
    /// Gateway's session id: `cs_` and a hash.
    pub id: String,
    pub parent_id: String,
    /// The idempotency key the start sent: a retry with the same key is the same session.
    pub key: String,
    pub title: String,
    pub agent: SessionAgent,
    pub model: Option<String>,
    /// GitHub `owner/name`; None for a session with no repository.
    pub repo: Option<String>,
    /// The parent's depth plus one, as this computer counts it. Gateway counts its own.
    pub depth: u32,
    pub created_at: i64,
    /// The last turn end (its event number on the machine) the parent read.
    pub delivered_seq: i64,
    /// The parent read that the session ended.
    pub delivered_end: bool,
}

/// What `POST /v1/sessions` takes for a cloud child.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudStart {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub agent: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub prompt: String,
    pub title: String,
    pub idempotency_key: String,
    pub started_by: StartedBy,
    /// The child's mode: the one it asked for, never above its parent's chain ([`child_mode`]). Gateway checks it
    /// against the `startedBy` session's.
    pub permission_mode: PermissionMode,
}

impl CloudStart {
    pub fn check_agent(&self) -> Result<(), CloudRefusal> {
        crate::local_acp::require_builtin_wire(&self.agent).map_err(|message| CloudRefusal {
            status: 0,
            code: None,
            message,
        })
    }
}

pub use nexus_client::sessions::{Session as CloudSession, StartedBy, State as CloudState};

/// A Gateway refusal: its HTTP status, its machine-readable code and its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudRefusal {
    pub status: u16,
    pub code: Option<String>,
    pub message: String,
}

impl From<nexus_client::Error> for CloudRefusal {
    fn from(error: nexus_client::Error) -> CloudRefusal {
        match error {
            nexus_client::Error::Core(core) => CloudRefusal {
                status: core.status,
                code: core.code.clone(),
                message: core.message.clone(),
            },
            nexus_client::Error::Transport(_) => CloudRefusal {
                status: 0,
                code: None,
                message: error.to_string(),
            },
        }
    }
}

/// Gateway's session routes, as a cloud child uses them. The host gives one ([`crate::Host::cloud_sessions`]); the
/// tests give a fake.
pub trait CloudSessions: Send + Sync + 'static {
    /// `POST /v1/sessions`. A resend with the same idempotency key answers the same session.
    fn start(&self, start: CloudStart) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>>;
    /// `GET /v1/sessions/{id}`.
    fn read(&self, id: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>>;
    /// `POST /v1/sessions/{id}/messages`.
    fn message(&self, id: String, text: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>>;
    /// `POST /v1/sessions/{id}/stop`. A stop of an ended session changes nothing.
    fn stop(&self, id: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>>;
    /// The latest page of the events the session's machine stored for `thread`, as Gateway answers it.
    fn history(&self, machine: String, thread: String) -> BoxFuture<'static, Result<Value, CloudRefusal>>;
}

/// [`CloudSessions`] over Gateway's HTTP client.
pub struct GatewaySessions {
    client: nexus_client::Client,
}

impl GatewaySessions {
    pub fn new(client: nexus_client::Client) -> GatewaySessions {
        GatewaySessions { client }
    }
}

impl CloudSessions for GatewaySessions {
    fn start(&self, start: CloudStart) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        let client = self.client.clone();
        Box::pin(async move {
            start.check_agent()?;
            let body = serde_json::to_value(&start).unwrap_or(Value::Null);
            sessions::start(&client, body, &start.idempotency_key, &[])
                .await
                .map_err(|error| {
                    let mut refusal = CloudRefusal::from(error);
                    if refusal.status != 0 {
                        refusal.message = words::start_refusal(refusal.status, refusal.code.as_deref()).into();
                    }
                    refusal
                })
        })
    }

    fn read(&self, id: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        let client = self.client.clone();
        Box::pin(async move { Ok(sessions::get(&client, &id).await?) })
    }

    fn message(&self, id: String, text: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        let client = self.client.clone();
        Box::pin(async move { Ok(sessions::message(&client, &id, &text).await?) })
    }

    fn stop(&self, id: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        let client = self.client.clone();
        Box::pin(async move { Ok(sessions::stop(&client, &id).await?) })
    }

    fn history(&self, machine: String, thread: String) -> BoxFuture<'static, Result<Value, CloudRefusal>> {
        let client = self.client.clone();
        Box::pin(async move {
            let query = format!("limit={}", history::PAGE);
            Ok(sessions::history_page(&client, &machine, &thread, &query).await?)
        })
    }
}

/// Why a cloud child can't start on this computer: the host has no Gateway session routes.
pub(crate) const NO_CLOUD: &str =
    "This computer can't start a cloud subsession: Nexus is not signed in here, or this build has no cloud sessions.";

/// Why a cloud child can't name its parent to Gateway: the parent has no session Gateway knows yet.
pub(crate) const NO_PARENT_SESSION: &str = "This session has no Nexus session yet, so Gateway can't place a cloud \
                                             subsession under it. Try again after its first turn.";

/// The Gateway code of a refusal, kept in the tool result's `code`. A refusal with no code is a failure.
pub(crate) fn refusal_error(refusal: CloudRefusal) -> OrchError {
    let mut error = OrchError::new(OrchCode::Failed, refusal.message);
    error.gateway_code = refusal.code;
    error
}

/// The mode a cloud child runs in: the one it asked for, else its parent's ceiling, and never above that ceiling.
pub(crate) fn child_mode(asked: Option<PermissionMode>, ceiling: PermissionMode) -> PermissionMode {
    asked.unwrap_or(ceiling).lower(ceiling)
}

/// The body of a cloud child's start: its repository from the project's first GitHub remote, its title, the
/// parent's session as `startedBy`, and its mode under `ceiling`, the parent chain's.
pub(crate) fn cloud_start(
    child: &StartChild,
    remotes: &[String],
    started_by: StartedBy,
    key: String,
    ceiling: PermissionMode,
) -> Result<CloudStart, OrchError> {
    if let Err(reason) = crate::local_acp::require_builtin(child.agent) {
        return refuse(OrchCode::BadInput, reason);
    }
    let prompt = child.prompt.trim();
    if prompt.is_empty() || prompt.chars().count() > MAX_CLOUD_PROMPT {
        return refuse(
            OrchCode::BadInput,
            format!("A prompt has 1 to {MAX_CLOUD_PROMPT} characters."),
        );
    }
    if prompt.starts_with(super::results::RESULTS_HEADER) {
        return refuse(OrchCode::BadInput, super::results::FORGED);
    }
    let title = child.title.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if title.is_some_and(|t| t.chars().count() > MAX_TITLE) {
        return refuse(
            OrchCode::BadInput,
            format!("A title has at most {MAX_TITLE} characters."),
        );
    }
    Ok(CloudStart {
        repo: remotes.iter().find_map(|remote| github_repo(remote)),
        agent: child.agent.as_str().to_string(),
        model: child.model.clone().filter(|model| !model.trim().is_empty()),
        prompt: prompt.to_string(),
        title: title.map_or_else(|| title_of(prompt), str::to_string),
        idempotency_key: key,
        started_by,
        permission_mode: child_mode(child.permission_mode, ceiling),
    })
}

impl Workbench {
    /// Starts a child of `parent_id` on `transport`. [`ChildTransport::Local`] is [`Workbench::start_child`]. On
    /// [`ChildTransport::Gateway`], Gateway starts a cloud session with the parent as its `startedBy`, and this
    /// computer keeps its row. Its id is Gateway's (`cs_…`).
    ///
    /// A cloud child is refused here for the parent's own checks (`org_mismatch`, `halted`, `off`, `project_not_open`,
    /// `project_untrusted`, `plan_mode`) or bad input (`bad_input`).
    /// It also fails (`failed`) without a cloud host or a Nexus session for the parent. Gateway refuses the tree's limits: its code comes back in the error ([`OrchError::gateway_code`]).
    pub async fn start_child_on(
        &self,
        parent_id: &str,
        child: StartChild,
        transport: ChildTransport,
    ) -> Result<ChildStart, OrchError> {
        if let Err(reason) = crate::local_acp::require_builtin(child.agent) {
            return refuse(OrchCode::BadInput, reason);
        }
        match transport {
            ChildTransport::Local => self
                .start_child(parent_id, child)
                .await
                .map(|summary| ChildStart::Local(Box::new(summary))),
            ChildTransport::Gateway => self.start_cloud_child(parent_id, child).await.map(ChildStart::Gateway),
        }
    }

    async fn start_cloud_child(&self, parent_id: &str, child: StartChild) -> Result<CloudChild, OrchError> {
        let Some(parent) = self.reader().thread(parent_id)?.filter(|p| self.in_scope(&p.scope)) else {
            return refuse(
                OrchCode::OrgMismatch,
                "That session is not in the organization Nexus is signed in to.",
            );
        };
        if let Some(refusal) = self.start_refusal(parent_id)? {
            return refuse(OrchCode::Halted, refusal);
        }
        let ceiling = self.cloud_parent_checks(&parent)?;
        let key = match &child.key {
            Some(key) if key.is_empty() || key.chars().count() > MAX_KEY => {
                return refuse(OrchCode::BadInput, format!("A key has 1 to {MAX_KEY} characters."));
            }
            Some(key) => key.clone(),
            None => uuid::Uuid::new_v4().to_string(),
        };
        let Some(sessions) = self.inner.host.cloud_sessions() else {
            return refuse(OrchCode::Failed, NO_CLOUD);
        };
        let gate = self.creation_gate(&format!("cloud:{parent_id}:{key}"));
        let _gate = gate.lock().await;
        if let Some(existing) = self.store().cloud_child_by_key(parent_id, &key)? {
            return Ok(existing);
        }
        let Some(started_by) = self.started_by(&parent) else {
            return refuse(OrchCode::Failed, NO_PARENT_SESSION);
        };
        let project = self.project(&parent.summary.project_id)?;
        // Gateway derives the session's id from the person and the key: the parent's id keeps two parents' keys apart.
        let wire_key = super::keyed_id(parent_id, &key);
        let start = cloud_start(&child, &project.remotes, started_by, wire_key, ceiling)?;
        let session = sessions.start(start.clone()).await.map_err(refusal_error)?;
        let row = CloudChild {
            id: session.id,
            parent_id: parent_id.to_string(),
            key,
            title: start.title,
            agent: child.agent,
            model: start.model,
            repo: start.repo,
            depth: parent.summary.depth + 1,
            created_at: now_ms(),
            delivered_seq: 0,
            delivered_end: false,
        };
        self.store().insert_cloud_child(&row)?;
        Ok(row)
    }

    /// Checks the parent's orchestration setting, caller trust and permission mode before a cloud start. Answers the
    /// highest mode a child may run in: the lowest of the parent's chain.
    fn cloud_parent_checks(&self, parent: &ThreadRecord) -> Result<PermissionMode, OrchError> {
        if !parent.summary.orchestration {
            return refuse(
                OrchCode::Off,
                "This session can't start other sessions: its orchestration is off.",
            );
        }
        self.caller_trusted(parent)?
            .require_free("A review session can't start cloud subsessions.")?;
        let mut chain = vec![parent.clone()];
        chain.extend(self.ancestors(parent)?);
        let mode = self.mode_ceiling(&chain).unwrap_or(parent.summary.permission_mode);
        if mode == crate::PermissionMode::Plan {
            return refuse(OrchCode::PlanMode, "A session in Plan only can't start other sessions.");
        }
        Ok(mode)
    }

    /// The parent as Gateway knows it: the cloud session it runs as, else its latest Nexus session.
    fn started_by(&self, parent: &ThreadRecord) -> Option<StartedBy> {
        self.inner
            .host
            .cloud_session(&parent.summary.id)
            .or_else(|| parent.summary.nexus_sessions.last().cloned())
            .map(StartedBy::session)
    }

    /// The parent's cloud children, oldest first.
    pub fn cloud_children(&self, parent_id: &str) -> crate::Result<Vec<CloudChild>> {
        self.store().cloud_children(parent_id)
    }
}

/// What [`Workbench::start_child_on`] started.
#[derive(Debug, Clone, PartialEq)]
pub enum ChildStart {
    Local(Box<crate::event::ThreadSummary>),
    Gateway(CloudChild),
}

impl ChildStart {
    /// The child's id: a local session's `t_…`, or Gateway's `cs_…`.
    pub fn id(&self) -> &str {
        match self {
            ChildStart::Local(summary) => &summary.id,
            ChildStart::Gateway(child) => &child.id,
        }
    }
}

#[cfg(test)]
#[path = "cloud_tests.rs"]
mod tests;
