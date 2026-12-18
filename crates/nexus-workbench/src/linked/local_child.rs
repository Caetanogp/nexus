//! Local children: a session that a cloud session (or another of the person's sessions) starts on this computer.
//! Gateway keeps it as a session of its own (`cs_…`, `location: "local"`) and queues its inputs for this computer. It
//! never connects to the computer. This computer reads its queue ([`LocalChildren::queue`]), takes each session as its
//! runner, runs each input in order and confirms it ([`LocalChildren::delivered`]).
//!
//! A message is the thread's next turn, and a stop stops its agent. After each pass, each thread's newest finished turn
//! goes back to Gateway ([`LocalChildren::turn`]), where the parent reads it as the child's result.
//!
//! A start runs as a session of its project in a new worktree, with Auto permissions. The project is the one whose
//! GitHub remote is the session's repository. Its thread id comes from the session id, so a start sent twice makes one
//! thread. A session that is not this computer's, not local, or whose repository has no project here is refused: its
//! start is confirmed with an error, and Gateway marks it failed.
//!
//! [`Workbench::local_children_once`] is one pass. The host runs it on Gateway's `session` event and on a slow poll.
//! A Gateway that does not offer the queue route ([`Pass::NotOffered`]) is read again only every 5 minutes.

use futures::future::BoxFuture;
use nexus_client::computers;
use nexus_client::sessions::{Location, Session};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::cloud::CloudRefusal;
use super::results::turn_result_text;
use super::{Link, SPAWNED_BY_AGENT};
use crate::event::{PermissionMode, SessionAgent, TurnStatus, Via, WbEvent};
use crate::project_lookup::github_repo;
use crate::{NewThread, NewWorktree, Workbench};

#[cfg(test)]
#[path = "local_child_tests.rs"]
mod tests;

/// One queued session and its inputs, as `GET /v1/computers/{id}/sessions` lists them.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Queued {
    pub session: LocalSession,
    #[serde(default)]
    pub inputs: Vec<Input>,
}

/// A local session as Gateway answers it.
pub type LocalSession = Session;

/// One input to deliver, in `seq` order.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Input {
    pub seq: i64,
    pub kind: InputKind,
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputKind {
    Start,
    Message,
    Stop,
}

/// What `POST /v1/sessions/{id}/delivered` takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Delivered {
    pub fencing_token: i64,
    pub seq: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Gateway's routes for local children, as this computer uses them. The host gives one
/// ([`crate::Host::local_children`]); the tests give a fake.
pub trait LocalChildren: Send + Sync + 'static {
    /// `GET /v1/computers/{id}/sessions`.
    fn queue(&self, computer: String) -> BoxFuture<'static, Result<Vec<Queued>, CloudRefusal>>;
    /// `POST /v1/sessions/{id}/runner`: the fencing token.
    fn take(&self, session: String, computer: String) -> BoxFuture<'static, Result<i64, CloudRefusal>>;
    /// `POST /v1/sessions/{id}/delivered`.
    fn delivered(&self, session: String, delivered: Delivered) -> BoxFuture<'static, Result<(), CloudRefusal>>;
    /// `POST /v1/sessions/{id}/turns`.
    fn turn(&self, session: String, turn: Turn) -> BoxFuture<'static, Result<(), CloudRefusal>>;
}

/// What `POST /v1/sessions/{id}/turns` takes: a finished turn of the child's thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Turn {
    pub fencing_token: i64,
    /// The turn end's event number here. It grows.
    pub seq: i64,
    /// `completed`, `interrupted` or `error`.
    pub status: String,
    /// The failure reason or the agent's last top-level text in the turn.
    pub text: String,
}

/// [`LocalChildren`] over Gateway's HTTP client.
pub struct GatewayLocalChildren {
    client: nexus_client::Client,
}

impl GatewayLocalChildren {
    pub fn new(client: nexus_client::Client) -> GatewayLocalChildren {
        GatewayLocalChildren { client }
    }
}

fn unknown(error: serde_json::Error) -> CloudRefusal {
    CloudRefusal {
        status: 0,
        code: None,
        message: format!("Gateway answered in an unknown form: {error}"),
    }
}

impl LocalChildren for GatewayLocalChildren {
    fn queue(&self, computer: String) -> BoxFuture<'static, Result<Vec<Queued>, CloudRefusal>> {
        let client = self.client.clone();
        Box::pin(async move {
            let answer = client.get(&computers::sessions(&computer)).await?;
            serde_json::from_value(answer["sessions"].clone()).map_err(unknown)
        })
    }

    fn take(&self, session: String, computer: String) -> BoxFuture<'static, Result<i64, CloudRefusal>> {
        let client = self.client.clone();
        Box::pin(async move {
            let answer = client
                .post(&computers::session_runner(&session), json!({ "runnerId": computer }))
                .await?;
            answer["fencingToken"].as_i64().ok_or_else(|| CloudRefusal {
                status: 0,
                code: None,
                message: "Gateway took the session but named no fencing token.".into(),
            })
        })
    }

    fn delivered(&self, session: String, delivered: Delivered) -> BoxFuture<'static, Result<(), CloudRefusal>> {
        let client = self.client.clone();
        Box::pin(async move {
            let body = serde_json::to_value(&delivered).map_err(unknown)?;
            client.post(&computers::session_delivered(&session), body).await?;
            Ok(())
        })
    }

    fn turn(&self, session: String, turn: Turn) -> BoxFuture<'static, Result<(), CloudRefusal>> {
        let client = self.client.clone();
        Box::pin(async move {
            let body = serde_json::to_value(&turn).map_err(unknown)?;
            client.post(&computers::session_turns(&session), body).await?;
            Ok(())
        })
    }
}

/// What one pass found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// The queue was read, or could not be read this time.
    Offered,
    /// This Gateway does not offer the queue route (405, or 404 for no such route).
    NotOffered,
}

impl Pass {
    /// How long to wait before the next pass. With the `live` stream open, each `session` event starts a pass, so the
    /// poll only catches a stream that went quiet without ending.
    pub fn wait(self, live: bool) -> std::time::Duration {
        match (self, live) {
            (Pass::NotOffered, _) => std::time::Duration::from_secs(300),
            (Pass::Offered, true) => crate::session_sync::LIVE_BACKSTOP,
            (Pass::Offered, false) => std::time::Duration::from_secs(20),
        }
    }
}

/// Why a local child does not start here, in the words its parent reads.
pub(crate) const NOT_MINE: &str = "This session is not one this computer runs.";
pub(crate) const NO_PROJECT: &str = "This computer has no project for the session's repository.";
pub(crate) const NO_PROMPT: &str = "The start has no prompt.";
pub(crate) const NO_TEXT: &str = "The message has no text.";
pub(crate) const NOT_STARTED: &str = "This session did not start on this computer.";

/// The longest turn text Gateway takes.
const MAX_TURN_TEXT: usize = 100_000;

/// The thread a local child runs as: the same for each start of one session.
pub fn thread_request_id(session: &str) -> String {
    uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_URL,
        format!("nexus-local-child:{session}").as_bytes(),
    )
    .to_string()
}

fn child_identity(session: &LocalSession) -> Result<(SessionAgent, Via), String> {
    let agent = match session.agent.as_deref() {
        None => SessionAgent::Claude,
        Some(raw) => SessionAgent::parse(raw).ok_or_else(|| format!("Unknown agent {raw:?}."))?,
    };
    let via = match session.payer.as_deref() {
        Some("plan") => Via::Subscription,
        None | Some("nexus") => Via::Nexus,
        Some(raw) => return Err(format!("Unknown payer {raw:?}.")),
    };
    Ok((agent, via))
}

fn runs_here(session: &LocalSession, computer: &str) -> bool {
    session.location == Some(Location::Local)
        && session.computer.as_ref().is_some_and(|own| own.id == computer)
        && !session.state.ended()
}

enum Claim {
    Run(SessionAgent, Via),
    Resume(SessionAgent, Via, String),
    Reject,
}

impl Workbench {
    /// One pass over this computer's local children (see the module). Each session is taken once per pass, and its
    /// inputs run in order. An input that fails to confirm stays queued in Gateway, so the next pass sends it again.
    pub async fn local_children_once(&self) -> Pass {
        let scope = self.config().scope;
        let Some(gateway) = self.inner.host.local_children() else {
            return Pass::Offered;
        };
        let computer = match self.computer_id() {
            Ok(computer) => computer,
            Err(error) => {
                log(format_args!("this computer has no id: {error}"));
                return Pass::Offered;
            }
        };
        let queue = match gateway.queue(computer.clone()).await {
            Ok(queue) => queue,
            Err(refusal) if nexus_client::error::not_offered(refusal.status, refusal.code.as_deref()) => {
                return Pass::NotOffered;
            }
            Err(refusal) => {
                log(format_args!("the queue could not be read: {}", refusal.message));
                return Pass::Offered;
            }
        };
        let mut tokens = std::collections::HashMap::new();
        let mut refused = std::collections::HashSet::new();
        for queued in queue {
            if !self.in_scope(&scope) {
                return Pass::Offered;
            }
            let id = queued.session.id.clone();
            let identity = match self.checked_child_identity(&queued.session, &scope, &computer) {
                Ok(identity) => identity,
                Err(error) => {
                    log(format_args!("{error}"));
                    refused.insert(id);
                    continue;
                }
            };
            if matches!(identity, Claim::Reject) {
                refused.insert(id.clone());
                if queued.inputs.is_empty() {
                    continue;
                }
            }
            match self
                .local_child(gateway.as_ref(), &computer, queued, identity, &scope)
                .await
            {
                Ok(token) => {
                    tokens.insert(id, token);
                }
                Err(refusal) => log(format_args!("a local child could not be run: {}", refusal.message)),
            }
        }
        self.report_local_turns(gateway.as_ref(), &computer, &mut tokens, &refused, &scope)
            .await;
        Pass::Offered
    }

    fn checked_child_identity(&self, session: &LocalSession, scope: &str, computer: &str) -> Result<Claim, String> {
        use crate::store::ChildIdentity;
        let mapped = self.store().child_mapping(&session.id)?;
        let thread = match &mapped {
            Some((id, _)) => id.clone(),
            None => crate::creation_thread_id(&thread_request_id(&session.id))?,
        };
        let saved = self.reader().child_identity(&thread, scope)?;
        let claim = match saved {
            ChildIdentity::Foreign => return Err(NOT_MINE.into()),
            ChildIdentity::Unknown => Claim::Reject,
            ChildIdentity::Missing if mapped.is_some() => Claim::Reject,
            ChildIdentity::Missing => match child_identity(session) {
                Ok((agent, via)) => Claim::Run(agent, via),
                Err(_) => Claim::Reject,
            },
            ChildIdentity::Known(agent, via) => {
                let blocked = matches!(mapped, Some((_, true)));
                match child_identity(session) {
                    Ok((asked, payer))
                        if (session.agent.is_none() || agent == asked) && (session.payer.is_none() || via == payer) =>
                    {
                        if !blocked {
                            Claim::Run(agent, via)
                        } else if session.agent.is_some() && session.payer.is_some() && runs_here(session, computer) {
                            Claim::Resume(agent, via, thread.clone())
                        } else {
                            Claim::Reject
                        }
                    }
                    _ => Claim::Reject,
                }
            }
        };
        if matches!(claim, Claim::Reject) && mapped.is_some() {
            self.store().block_child_reports(&session.id, &thread, scope)?;
        }
        Ok(claim)
    }

    /// Reports each local child's newest finished turn that Gateway has not taken yet. A child the pass did not take is
    /// taken here first, which renews its lease. A refusal (the session ended, or another runner holds it) waits for the
    /// next pass.
    async fn report_local_turns(
        &self,
        gateway: &dyn LocalChildren,
        computer: &str,
        tokens: &mut std::collections::HashMap<String, i64>,
        refused: &std::collections::HashSet<String>,
        scope: &str,
    ) {
        let children = match self.store().reporting_children() {
            Ok(children) => children,
            Err(error) => return log(format_args!("the local children could not be read: {error}")),
        };
        for child in children {
            if !self.in_scope(scope) {
                return;
            }
            if refused.contains(&child.session_id) {
                continue;
            }
            let Some(turn) = self.local_turn(&child.thread_id, child.reported_seq, scope) else {
                continue;
            };
            let token = match tokens.get(&child.session_id) {
                Some(token) => *token,
                None => match gateway.take(child.session_id.clone(), computer.to_string()).await {
                    Ok(token) => *tokens.entry(child.session_id.clone()).or_insert(token),
                    Err(refusal) => {
                        log(format_args!("a local child's turn waits: {}", refusal.message));
                        continue;
                    }
                },
            };
            if !self.in_scope(scope) {
                return;
            }
            let seq = turn.seq;
            let turn = Turn {
                fencing_token: token,
                ..turn
            };
            match gateway.turn(child.session_id.clone(), turn).await {
                Ok(()) => {
                    if let Err(error) = self.store().set_local_child_reported(&child.session_id, seq) {
                        log(format_args!("a reported turn was not recorded: {error}"));
                    }
                }
                Err(refusal) => log(format_args!(
                    "a local child's turn was not reported: {}",
                    refusal.message
                )),
            }
        }
    }

    /// The newest finished turn of `thread` after event `after`, with no token yet.
    fn local_turn(&self, thread: &str, after: i64, scope: &str) -> Option<Turn> {
        let reader = self.reader();
        if reader.thread(thread).ok()??.scope != scope {
            return None;
        }
        let ends = reader.last_turn_ends(thread).ok()?;
        let end = ends.first().filter(|end| end.seq > after)?;
        let WbEvent::TurnEnd { status, error, .. } = &end.event else {
            return None;
        };
        let since = ends.get(1).map_or(0, |previous| previous.seq);
        let text = turn_result_text(*status, error.as_deref(), || reader.last_text(thread, since, end.seq))
            .unwrap_or_else(|_| error.clone());
        let status = match status {
            TurnStatus::Completed => "completed",
            TurnStatus::Interrupted => "interrupted",
            TurnStatus::Error => "error",
        };
        Some(Turn {
            fencing_token: 0,
            seq: end.seq,
            status: status.into(),
            text: text.unwrap_or_default().chars().take(MAX_TURN_TEXT).collect(),
        })
    }

    /// Takes `queued`'s session and runs its inputs in order. Answers the fencing token.
    async fn local_child(
        &self,
        gateway: &dyn LocalChildren,
        computer: &str,
        queued: Queued,
        claim: Claim,
        scope: &str,
    ) -> Result<i64, CloudRefusal> {
        let session = queued.session;
        let token = gateway.take(session.id.clone(), computer.to_string()).await?;
        if let Claim::Resume(agent, via, ref thread) = claim {
            if !self.in_scope(scope) {
                return Ok(token);
            }
            self.store()
                .resume_child_reports(&session.id, thread, scope, agent, via)
                .map_err(|message| CloudRefusal {
                    status: 0,
                    code: None,
                    message,
                })?;
        }
        let mut inputs = queued.inputs;
        inputs.sort_by_key(|input| input.seq);
        for input in inputs {
            if !self.in_scope(scope) {
                break;
            }
            let text = input.text.as_deref();
            let outcome = match claim {
                Claim::Reject => Err("This computer cannot run this session.".into()),
                Claim::Run(agent, via) | Claim::Resume(agent, via, _) => match input.kind {
                    InputKind::Start => self
                        .start_local_child(&session, computer, text, (agent, via))
                        .await
                        .map(Some),
                    InputKind::Message => self.message_local_child(&session.id, text).await.map(|()| None),
                    InputKind::Stop => self.stop_local_child(&session.id).map(|()| None),
                },
            };
            let (thread_id, error) = match outcome {
                Ok(thread) => (thread, None),
                Err(error) => (None, Some(error)),
            };
            let delivered = Delivered {
                fencing_token: token,
                seq: input.seq,
                thread_id,
                error,
            };
            gateway.delivered(session.id.clone(), delivered).await?;
        }
        Ok(token)
    }

    /// The thread local child `session` runs as here.
    fn local_child_thread(&self, session: &str) -> Result<String, String> {
        self.store()
            .thread_of_local_child(session)?
            .ok_or_else(|| NOT_STARTED.to_string())
    }

    /// A message from the child's parent: the next turn of its thread.
    async fn message_local_child(&self, session: &str, text: Option<&str>) -> Result<(), String> {
        let thread = self.local_child_thread(session)?;
        let text = text.map(str::trim).filter(|text| !text.is_empty()).ok_or(NO_TEXT)?;
        // The parent's message, sent on the person's path: a dormant child takes it only once brought back (`snooze.rs`).
        if let Some(refusal) = crate::snooze::dormant_refusal(&self.record(&thread)?.summary) {
            return Err(refusal.into());
        }
        self.send(&thread, text).await
    }

    /// The parent's stop: the child's agent stops, as the person's Stop does.
    fn stop_local_child(&self, session: &str) -> Result<(), String> {
        let thread = self.local_child_thread(session)?;
        self.stop(&thread)
    }

    /// Starts `session` on this computer: a new worktree of its repository's project, Auto permissions. Answers the
    /// thread id, or why it did not start.
    async fn start_local_child(
        &self,
        session: &LocalSession,
        computer: &str,
        prompt: Option<&str>,
        (agent, via): (SessionAgent, Via),
    ) -> Result<String, String> {
        if !runs_here(session, computer) {
            return Err(NOT_MINE.into());
        }
        let prompt = prompt.map(str::trim).filter(|text| !text.is_empty()).ok_or(NO_PROMPT)?;
        let repo = session.repo.as_deref().map(str::to_lowercase);
        let project = self
            .projects()?
            .into_iter()
            .filter(|project| !project.archived)
            .find(|project| {
                repo.is_some()
                    && project
                        .remotes
                        .iter()
                        .any(|remote| github_repo(remote).as_deref() == repo.as_deref())
            })
            .ok_or(NO_PROJECT)?;
        let new = NewThread {
            project_id: project.id,
            agent,
            model: session.model.clone().filter(|model| !model.trim().is_empty()),
            permission_mode: PermissionMode::Auto,
            effort: None,
            via,
            provider: None,
            text: prompt.to_string(),
            images: Vec::new(),
            worktree: Some(NewWorktree::default()),
            parent: self.parent_link(session),
            orchestration: false,
            name: None,
            fast: false,
        };
        let summary = self.create_thread_once(new, &thread_request_id(&session.id)).await?;
        if let Err(error) = self.store().set_local_child(&session.id, &summary.id) {
            log(format_args!("a local child's thread was not recorded: {error}"));
        }
        Ok(summary.id)
    }

    /// The link to the session that started `session`, when this computer runs that session as a local child. Another
    /// parent leaves the link to the sidebar (`code::cloud_children::nest`), which files Gateway's own tree. A thread
    /// that merely lists the session is no link: resume and fork leave two threads listing one session.
    fn parent_link(&self, session: &LocalSession) -> Option<Link> {
        let parent = session.parent_session_id.as_deref()?;
        let thread = self.store().thread_of_local_child(parent).ok().flatten()?;
        if !self.in_scope(&self.reader().thread(&thread).ok()??.scope) {
            return None;
        }
        Some(Link {
            thread_id: thread,
            spawned_by: SPAWNED_BY_AGENT.into(),
            group_id: None,
        })
    }

    /// This computer's id, as its presence and its queue name it.
    pub fn computer_id(&self) -> crate::Result<String> {
        self.store().computer_id()
    }

    /// The Gateway session (`cs_…`) that `thread_id` runs as, when it is a local child.
    pub fn local_child_session(&self, thread_id: &str) -> Option<String> {
        self.store().local_child_session(thread_id).ok().flatten()
    }
}

pub(crate) fn log(what: impl std::fmt::Display) {
    eprintln!("nexus-workbench: local children: {what}");
}

/// Gateway's `Session` with only an id, for a fake. The tests build their queue with it.
#[cfg(test)]
pub(crate) fn session_json(id: &str, computer: &str, repo: &str) -> serde_json::Value {
    json!({"id": id, "state": "starting", "location": "local", "computer": {"id": computer, "name": "here"},
           "repo": repo, "agent": "claude", "title": "Child", "payer": "nexus", "machine": null})
}
