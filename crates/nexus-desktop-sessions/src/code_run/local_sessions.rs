//! The Desktop session interface. The shared Engine sees built-in sessions only.

use nexus_remote::engine::Engine;
use nexus_workbench::{
    api::{CreateArgs, StartAuthority, UpdateArgs},
    event::{Decision, PermissionMode, SessionAgent, StoredEvent, ThreadSummary, Via},
    harness::harness,
    local_acp::{LOCAL_ONLY, SessionIdentity, is_custom_thread_id},
};
use serde_json::{Map, Value};
use std::sync::Arc;

use super::{AcpRunner, CodeRunner, local_session_projection as project, upload};
use crate::{attachments::Draft, services::browser_calls::Guard};

pub(super) const EXPIRED: &str = "This command's original source authority expired.";
const LOCAL_SETTINGS: &str = "This setting is unavailable for custom ACP sessions.";

#[derive(Debug)]
pub struct LocalSession {
    /// A saved custom session can outlive the profile ID format this version understands.
    pub identity: Option<SessionIdentity>,
    pub summary: ThreadSummary,
}

impl LocalSession {
    fn builtin(summary: ThreadSummary) -> Result<Self, String> {
        Ok(Self {
            identity: Some(SessionIdentity::new(summary.agent, None)?),
            summary,
        })
    }
}

#[derive(Clone)]
pub struct LocalSessions {
    engine: Engine,
    acp: Option<AcpRunner>,
    keep_running: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl CodeRunner {
    pub fn local_sessions(&self) -> LocalSessions {
        LocalSessions::new(self.api.clone(), self.acp_runner(), self.keep_running.clone())
    }
}

impl LocalSessions {
    pub(crate) fn new(
        engine: Engine,
        acp: Option<AcpRunner>,
        keep_running: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        let acp = if engine.remote().is_none() { acp } else { None };
        Self {
            engine,
            acp,
            keep_running,
        }
    }

    pub(crate) fn custom_enabled(&self) -> Option<&AcpRunner> {
        self.acp.as_ref().filter(|_| !(self.keep_running)())
    }

    fn custom_for(&self, id: &str) -> Result<Option<&AcpRunner>, String> {
        if is_custom_thread_id(id) {
            Ok(Some(self.custom_enabled().ok_or(LOCAL_ONLY)?))
        } else {
            Ok(None)
        }
    }

    pub async fn list(&self) -> Result<Vec<LocalSession>, String> {
        let (threads, _, _) = self.engine.sessions().await?;
        let mut sessions = threads
            .into_iter()
            .map(LocalSession::builtin)
            .collect::<Result<Vec<_>, _>>()?;
        self.append_custom(&mut sessions, |session| session).await;
        Ok(sessions)
    }

    pub(crate) async fn append_custom<T>(&self, sessions: &mut Vec<T>, map: impl Fn(LocalSession) -> T) {
        if let Some(acp) = self.custom_enabled() {
            match acp.threads().await {
                Ok(threads) if self.custom_enabled().is_some() => {
                    sessions.extend(threads.into_iter().map(project::session).map(map));
                }
                Err(error) if error != LOCAL_ONLY => log::warn!("Could not list local ACP sessions: {error}"),
                _ => {}
            }
        }
    }

    pub async fn resolve(&self, id: &str) -> Result<LocalSession, String> {
        if let Some(acp) = self.custom_for(id)? {
            let id = id.to_owned();
            let session = acp
                .read_history(move |history| history.thread(&id).map(project::session))
                .await?;
            self.custom_enabled().ok_or(LOCAL_ONLY)?;
            return Ok(session);
        }
        let (threads, _, _) = self.engine.sessions().await?;
        let summary = threads
            .into_iter()
            .find(|thread| thread.id == id)
            .ok_or_else(|| format!("No such session: {id}."))?;
        LocalSession::builtin(summary)
    }

    pub async fn events(&self, id: String, after: i64) -> Result<Vec<StoredEvent>, String> {
        if let Some(acp) = self.custom_for(&id)? {
            let events = acp.events(id.clone()).await?;
            self.custom_enabled().ok_or(LOCAL_ONLY)?;
            return Ok(project::events(&id, after, events));
        }
        self.engine.thread_events(id, after).await
    }

    pub(crate) async fn latest_events(&self, id: String, limit: usize) -> Result<Vec<StoredEvent>, String> {
        let Some(acp) = self.custom_for(&id)? else {
            return self.engine.latest_events(id, limit).await;
        };
        let thread = id.clone();
        let events = acp
            .read_history(move |history| history.latest_events(&thread, limit))
            .await?;
        self.custom_enabled().ok_or(LOCAL_ONLY)?;
        Ok(project::events(&id, 0, events))
    }

    pub async fn start(
        &self,
        identity: SessionIdentity,
        args: CreateArgs,
        branch_prefix: Option<String>,
        source: Option<&StartAuthority>,
        current: Option<Guard>,
    ) -> Result<LocalSession, String> {
        if identity.agent().as_str() != args.agent {
            return Err("The session agent does not match the requested identity.".into());
        }
        match identity {
            SessionIdentity::Builtin(_) => LocalSession::builtin(
                self.engine
                    .thread_create_at_scope(args, branch_prefix, source, current.as_deref())
                    .await?,
            ),
            SessionIdentity::Acp(profile) => {
                let keep_running = self.keep_running.clone();
                let valid: Guard = Arc::new(move || !keep_running() && current.as_ref().is_none_or(|valid| valid()));
                let acp = self.custom_enabled().ok_or(LOCAL_ONLY)?;
                let behavior = harness(identity.agent());
                check_model(args.model.is_some(), args.effort.is_some(), args.fast)?;
                if !args.permission_mode.is_empty() && args.permission_mode != behavior.default_mode().as_str() {
                    check_mode(&args.permission_mode)?;
                }
                if args.via != Via::Subscription.as_str()
                    || args.provider.is_some()
                    || args.worktree.is_some()
                    || args.orchestration == Some(true)
                    || args.name.is_some()
                    || args.request_id.is_some()
                {
                    return Err(LOCAL_SETTINGS.into());
                }
                check_attachments(!args.images.is_empty(), !args.files.is_empty())?;
                if args.text.trim().is_empty() {
                    return Err("Write a first message for the agent.".into());
                }
                let thread = acp
                    .start_thread(profile, args.project_id, args.text, source.cloned(), Some(valid))
                    .await?;
                self.custom_enabled().ok_or(LOCAL_ONLY)?;
                Ok(project::session(thread))
            }
        }
    }

    pub async fn send(
        &self,
        id: &str,
        text: &str,
        attachments: &Draft,
        queued: bool,
        authority: Option<String>,
    ) -> Result<(), String> {
        if let Some(acp) = self.custom_for(id)? {
            check_attachments(!attachments.images.is_empty(), !attachments.files.is_empty())?;
            // The ACP runtime already queues prompts behind the current turn.
            if text.trim().is_empty() {
                return Err("The message is empty.".into());
            }
            return acp.prompt(id.to_owned(), text.trim_end().to_owned()).await;
        }
        let files = upload(&self.engine, id, attachments).await?;
        let images = crate::attachments::session_images(attachments);
        let send = self.engine.send_files_as(id, text, images, files, queued);
        nexus_workbench::app_actions::mcp::with_desktop_input(authority, send).await
    }

    pub async fn interrupt(&self, id: String) -> Result<(), String> {
        if let Some(acp) = self.custom_for(&id)? {
            return acp.interrupt(id).await;
        }
        self.engine.interrupt(&id).await
    }

    pub async fn stop(&self, id: String) -> Result<(), String> {
        if let Some(acp) = self.custom_for(&id)? {
            return acp.stop(id).await;
        }
        self.engine.stop(&id).await
    }

    pub async fn interrupt_guarded(&self, id: String, valid: Guard) -> Result<(), String> {
        if let Some(acp) = self.custom_for(&id)? {
            let keep_running = self.keep_running.clone();
            return acp
                .interrupt_guarded(id, Arc::new(move || !keep_running() && valid()))
                .await;
        }
        self.engine.interrupt_guarded(&id, valid.as_ref()).await
    }

    pub(crate) async fn pending_custom_approvals(&self, id: String) -> Result<Vec<String>, String> {
        let acp = self.custom_for(&id)?.ok_or(LOCAL_ONLY)?;
        let pending = acp.pending_approvals(id).await?;
        self.custom_enabled().ok_or(LOCAL_ONLY)?;
        Ok(pending)
    }

    pub async fn approve(
        &self,
        id: String,
        request: String,
        decision: Decision,
        message: Option<String>,
        suggestion: Option<usize>,
        answers: Option<Map<String, Value>>,
    ) -> Result<(), String> {
        if let Some(acp) = self.custom_for(&id)? {
            if !matches!(decision, Decision::Allow | Decision::Deny)
                || message.is_some()
                || suggestion.is_some()
                || answers.is_some()
            {
                return Err(LOCAL_SETTINGS.into());
            }
            return acp.decide(id, request, decision == Decision::Allow).await;
        }
        self.engine
            .approve(id, request, decision, message, suggestion, answers)
            .await
    }

    pub async fn update(&self, args: UpdateArgs) -> Result<LocalSession, String> {
        let Some(acp) = self.custom_for(&args.thread_id)? else {
            return LocalSession::builtin(self.engine.thread_update(args).await?);
        };
        let UpdateArgs {
            thread_id,
            archived,
            pinned,
            name,
            title,
            model,
            effort,
            permission_mode,
            fast,
            orchestration,
            continue_at_reset,
            snoozed_until,
            keep_listed,
            settled,
            account,
        } = args;
        if let Some(mode) = permission_mode {
            check_mode(&mode)?;
        }
        check_model(model.is_some(), effort.is_some(), fast)?;
        if account.is_some() && harness(SessionAgent::Acp).accounts().is_none() {
            return Err("This session does not run on a plan account.".into());
        }
        if continue_at_reset == Some(true) {
            return Err("This session is not waiting for a plan's usage limit to reset.".into());
        }
        if orchestration.is_some() || snoozed_until.is_some() || keep_listed.is_some() || settled.is_some() {
            return Err(LOCAL_SETTINGS.into());
        }
        let name = name.map(|name| Some(name).filter(|name| !name.is_empty()));
        let thread = acp.update_details(thread_id, archived, pinned, name, title).await?;
        self.custom_enabled().ok_or(LOCAL_ONLY)?;
        Ok(project::session(thread))
    }
}

fn check_model(model: bool, effort: bool, fast: Option<bool>) -> Result<(), String> {
    let agent = SessionAgent::Acp;
    let behavior = harness(agent);
    if fast == Some(true) && !nexus_workbench::driver::fast_allowed(agent, Via::Subscription) {
        return Err("Fast mode is for Claude Code, and for Codex on your ChatGPT plan.".into());
    }
    if (model && !behavior.reads_model_catalog()) || (effort && !behavior.session_features().effort_selection) {
        return Err(LOCAL_SETTINGS.into());
    }
    Ok(())
}

fn check_mode(mode: &str) -> Result<(), String> {
    let mode = PermissionMode::parse(mode).ok_or_else(|| format!("Unknown permission mode {mode}."))?;
    nexus_workbench::driver::check_mode(SessionAgent::Acp, mode, None)
}

fn check_attachments(images: bool, files: bool) -> Result<(), String> {
    if images {
        return Err(format!(
            "{} does not support images. Remove the image and send the message again.",
            harness(SessionAgent::Acp).label()
        ));
    }
    if files {
        return Err("This computer cannot save shared files for a local provider session.".into());
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[path = "local_sessions_tests.rs"]
mod tests;
