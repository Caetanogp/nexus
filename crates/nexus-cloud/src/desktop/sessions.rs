//! A cloud session Gateway starts: `POST /v1/sessions` with a Gateway project, with one repository, or with neither
//! (an empty workspace). Gateway gives the session a machine of its own, sets the repository up at boot, and starts the
//! session there with the first message. The app then reaches that machine through the relay, as any of its cloud
//! machines (`GET /v1/cloud/machines` lists it with `sessionId` `cs_…`).

use nexus_client::sessions;
use nexus_credentials::person_github::TOKEN_HEADER as GITHUB_TOKEN_HEADER;
use nexus_workbench::event::Effort;
use serde_json::{Value, json};

use super::gateway::{GatewayCloud, GatewayMachine, error, start_error};
use super::{CHANGED, Cloud, MachineView};
use crate::{Error, Result};

/// What a start names at Gateway: a Gateway project, one repository, or neither.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// `prj_…`: every repository of the project the person can read, and the project's setup.
    Project(String),
    /// `owner/name`: that repository alone.
    Repo(String),
    /// Neither: an empty workspace, with no clone and no setup (`NEXUS_CLOUD_PLAIN_SESSIONS`).
    Plain,
}

/// A start: what `POST /v1/sessions` reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionStart {
    pub target: Target,
    /// The agent's id (`claude`, `codex`).
    pub agent: String,
    pub model: Option<String>,
    pub permission_mode: String,
    pub effort: Option<Effort>,
    /// The first message.
    pub prompt: String,
    pub title: String,
    /// The same on a retry, so Gateway answers the same session.
    pub key: String,
    /// `nexus` (Nexus credits) or `plan` (the person's own plan).
    pub payer: &'static str,
    /// The creation id (a UUID) the app starts the session's thread with, to send the first message itself with its
    /// attachments. Gateway then waits for that thread before it starts one, and its answer names the id it keeps
    /// ([`CloudSession::app_creation_id`]). None: Gateway starts the thread with the prompt alone.
    pub app_creation_id: Option<String>,
    /// The saved Claude account its machine runs on ([`super::CloudSetting::claude_primary`]); None: the one every
    /// machine gets. It stays on this computer: Gateway is not told.
    pub account: Option<String>,
}

impl SessionStart {
    /// The body with the host this app brings to the machine (`hostVersion`,
    /// [`nexus_remote::install::Source::cloud_host_version`]): Gateway holds the first turn until the machine's host
    /// reports that version, for a bounded time. None asks for no hold.
    pub fn body_for_host(&self, host_version: Option<&str>) -> Value {
        let mut body = self.body();
        if let Some(version) = host_version {
            body["hostVersion"] = json!(version);
        }
        body
    }

    /// The body. It names a project or a repository, never both, and neither for an empty workspace.
    pub fn body(&self) -> Value {
        let title = self.title.trim();
        let mut body = json!({
            "agent": self.agent,
            "model": self.model.as_deref().map(str::trim).filter(|model| !model.is_empty()),
            "permissionMode": self.permission_mode,
            "effort": self.effort,
            "prompt": self.prompt,
            "title": (!title.is_empty()).then_some(title),
            "idempotencyKey": self.key,
            "payer": self.payer,
        });
        if let Some(id) = &self.app_creation_id {
            body["appCreationId"] = json!(id);
        }
        match &self.target {
            Target::Project(project) => body["projectId"] = json!(project),
            Target::Repo(repo) => body["repo"] = json!(repo),
            Target::Plain => {}
        }
        body
    }
}

/// Gateway's session ([`nexus_client::sessions::Session`]) and its state.
pub use nexus_client::sessions::{Session as CloudSession, State};

impl GatewayCloud {
    /// Starts `start`: a project's session, one repository's, or an empty workspace's. `github` is the person's own
    /// GitHub token; without one, Gateway uses the GitHub connection saved in Nexus, else refuses with 409
    /// `github_connection_required`. `host_version` is the host this app brings to the machine
    /// ([`SessionStart::body_for_host`]).
    pub async fn start_session(
        &self,
        start: &SessionStart,
        github: Option<&str>,
        host_version: Option<&str>,
    ) -> Result<CloudSession> {
        nexus_workbench::local_acp::require_builtin_wire(&start.agent).map_err(Error::Other)?;
        let mut headers = Vec::new();
        if let Some(github) = github.map(str::trim).filter(|github| !github.is_empty()) {
            headers.push((GITHUB_TOKEN_HEADER.to_string(), github.to_string()));
        }
        sessions::start(self.client(), start.body_for_host(host_version), &start.key, &headers)
            .await
            .map_err(start_error)
    }

    /// Session `id` as Gateway has it now.
    pub async fn session(&self, id: &str) -> Result<CloudSession> {
        sessions::get(self.client(), id).await.map_err(error)
    }

    /// Stops session `id`: its agent stops, and its machine sleeps.
    pub async fn stop_session(&self, id: &str) -> Result<()> {
        match sessions::stop(self.client(), id).await.map_err(error) {
            Ok(_) | Err(Error::NotFound) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// What a start answered: Gateway's session, and its machine as this app saved it (None until Gateway names one: the
/// next list brings it).
#[derive(Debug, Clone)]
pub struct Started {
    pub session: CloudSession,
    pub machine: Option<MachineView>,
}

impl Cloud {
    /// Starts a session through Gateway (`POST /v1/sessions`), saves its machine and brings it up as any of the
    /// person's machines. Asked again with the same key, Gateway answers the same session. A refusal keeps Gateway's
    /// code, so the app can say why.
    pub async fn start_session(&self, start: &SessionStart) -> Result<Started> {
        nexus_workbench::local_acp::require_builtin_wire(&start.agent).map_err(Error::Other)?;
        let inner = &self.inner;
        let owner = inner.owner().map_err(Error::Other)?;
        // A sync waits, so it never forgets the machine between Gateway's answer and the save.
        let _sync = inner.sync_lock.lock().await;
        let owned = inner.provider(owner).map_err(Error::Other)?;
        let github = inner.secrets(owner).ok().and_then(|secrets| secrets.github);
        // The first turn runs on this app's host, not on an older one in the machine's image.
        let host_version = inner.env.source().cloud_host_version().await;
        let session = match owned
            .gateway()?
            .start_session(start, github.as_deref(), host_version.as_deref())
            .await
        {
            Ok(session) => session,
            Err(error) => {
                inner.refused(owner, &error);
                return Err(error);
            }
        };
        let repo = session.repo.as_deref().map(|repo| format!("https://github.com/{repo}"));
        let made = session.machine.as_ref().and_then(GatewayMachine::from_json);
        // Before the machine is saved, so its first connect already brings this account.
        if let Some(account) = &start.account {
            let id = made.as_ref().map_or(session.id.as_str(), |made| made.id.as_str());
            inner.bot_runs.keep_account(id, account);
        }
        let machine = match &made {
            None => None,
            Some(made) => {
                let saved = inner
                    .while_owner(owner, || {
                        inner.set_unavailable(None);
                        let machine = inner.add(made, repo.as_deref())?;
                        let live = inner.live_of(&machine.id);
                        if !live.creating() && live.remote().is_none() {
                            inner.spawn_bring_up(owner, &machine.id, &live);
                        }
                        Ok::<_, String>(inner.view(machine))
                    })
                    .ok_or_else(|| CHANGED.to_string())
                    .and_then(|saved| saved)
                    .map_err(Error::Other)?;
                Some(saved)
            }
        };
        Ok(Started { session, machine })
    }

    /// Gateway session `id` as it has it now.
    pub async fn gateway_session(&self, id: &str) -> Result<CloudSession> {
        let owner = self.inner.owner().map_err(Error::Other)?;
        let owned = self.inner.provider(owner).map_err(Error::Other)?;
        owned.gateway()?.session(id).await
    }

    /// Stops Gateway session `id`.
    pub async fn stop_gateway_session(&self, id: &str) -> Result<()> {
        let owner = self.inner.owner().map_err(Error::Other)?;
        let owned = self.inner.provider(owner).map_err(Error::Other)?;
        owned.gateway()?.stop_session(id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> SessionStart {
        SessionStart {
            target: Target::Project("prj_abcdefabcdef".into()),
            agent: "claude".into(),
            model: Some(" ".into()),
            permission_mode: "plan".into(),
            effort: None,
            prompt: "Fix the login".into(),
            title: "Fix the login".into(),
            key: "req-1".into(),
            payer: "nexus",
            app_creation_id: None,
            account: None,
        }
    }

    #[test]
    fn a_start_names_the_apps_creation_id_only_when_it_sends_the_first_message() {
        assert!(
            start().body().get("appCreationId").is_none(),
            "Gateway starts the thread itself"
        );
        let body = SessionStart {
            app_creation_id: Some("b35e7566-fd2d-41d7-8206-0eb4e82b4e01".into()),
            ..start()
        }
        .body();
        assert_eq!(body["appCreationId"], "b35e7566-fd2d-41d7-8206-0eb4e82b4e01");
    }

    #[test]
    fn a_project_start_names_the_project_and_never_a_repository() {
        let body = start().body();
        assert_eq!(body["projectId"], "prj_abcdefabcdef");
        assert!(body.get("repo").is_none(), "a project or a repository, never both");
        assert_eq!(body["idempotencyKey"], "req-1");
        assert_eq!(body["payer"], "nexus");
        assert_eq!(body["permissionMode"], "plan");
        assert_eq!(body["effort"], Value::Null);
        assert_eq!(body["model"], Value::Null, "a blank model lets the agent pick");
    }

    #[test]
    fn a_repository_start_names_the_repository_and_never_a_project() {
        let body = SessionStart {
            target: Target::Repo("acme/api".into()),
            ..start()
        }
        .body();
        assert_eq!(body["repo"], "acme/api");
        assert!(body.get("projectId").is_none(), "a project or a repository, never both");
        assert_eq!(body["prompt"], "Fix the login");
    }

    #[test]
    fn a_start_names_the_host_the_app_brings_only_when_it_brings_one() {
        let body = start().body_for_host(Some("0.15.3+abc1234"));
        assert_eq!(body["hostVersion"], "0.15.3+abc1234");
        assert_eq!(body["projectId"], "prj_abcdefabcdef");
        let body = start().body_for_host(None);
        assert!(
            body.get("hostVersion").is_none(),
            "no host named: Gateway holds nothing"
        );
    }

    #[test]
    fn an_empty_workspace_start_names_neither_a_project_nor_a_repository() {
        let body = SessionStart {
            target: Target::Plain,
            ..start()
        }
        .body();
        assert!(body.get("repo").is_none(), "a plain session clones nothing");
        assert!(body.get("projectId").is_none(), "a plain session has no project");
        assert_eq!(body["agent"], "claude");
        assert_eq!(body["prompt"], "Fix the login");
    }
}
