//! The key a cloud machine's host starts, reads, messages and stops cloud subsessions with: a key that acts for the
//! session's owner, in place of the machine's own token.
//!
//! The machine's token acts only on its own machine, so Gateway refuses it a session start (403
//! `machine_token_scope`). The host asks Gateway for the tools key of the machine's own cloud session
//! (`/v1/agents/tools-token`). Gateway says `owner: true` when that key may use the owner's session routes inside the
//! session's tree. Any other answer keeps the machine's token, as before, and Gateway's refusal reaches the agent.
//!
//! Gateway holds every limit: the tree, the owner's permissions, the child's mode. The host keeps the key in memory
//! until a minute before its `expiresAt`, and drops it when Gateway answers 401.

use std::sync::Arc;

use futures::future::BoxFuture;
use nexus_client::{Client, Error, agent_routes};
use nexus_workbench::linked::cloud::{CloudRefusal, CloudSession, CloudSessions, CloudStart, GatewaySessions};
use serde_json::Value;

use crate::secrets::HistorySecrets;
use crate::session_runner::SessionRunners;

/// How long before its `expiresAt` a key is asked for again.
const REFRESH_MARGIN_MS: i64 = 60_000;
/// How long a key without a readable `expiresAt` is used.
const UNDATED_MS: i64 = 5 * 60_000;
/// How long the machine's token is used after Gateway answered without an owner key.
const RETRY_MS: i64 = 60_000;

/// The owner key in a tools-token answer for `session`: `tools: true`, `owner: true`, and the same session. None for
/// any other answer, so a key that names no session, or another one, never acts for the owner.
pub(crate) fn owner_key(session: &str, answer: &Value) -> Option<String> {
    if answer.get("owner") != Some(&Value::Bool(true)) {
        return None;
    }
    if agent_routes::tools_key_session(answer).as_deref() != Some(session) {
        return None;
    }
    agent_routes::agent_tools_key(Some(answer))
}

/// Until when the key in `answer`, read at `now_ms`, is used: a minute before its `expiresAt`, or five minutes when
/// the answer has none.
pub(crate) fn used_until(answer: &Value, now_ms: i64) -> i64 {
    answer
        .get("expiresAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map_or(now_ms + UNDATED_MS, |at| at.timestamp_millis() - REFRESH_MARGIN_MS)
}

/// Until when the machine's token is used after `answer` gave no owner key. Gateway's own answer (a key without the
/// grant, or a 4xx) holds for a minute. A 5xx or a transport failure holds for no time: the next call asks again.
pub(crate) fn machine_until(answer: &Result<Value, Error>, now_ms: i64) -> i64 {
    match answer {
        Ok(_) => now_ms + RETRY_MS,
        Err(Error::Core(error)) if error.status < 500 => now_ms + RETRY_MS,
        Err(_) => now_ms,
    }
}

/// The client held for a session: the owner key's, or None for the machine's own.
struct Held {
    session: String,
    client: Option<Client>,
    until_ms: i64,
}

/// The owner key of the machine's session, asked for once and held until it is due.
#[derive(Default)]
pub(crate) struct OwnerKeys {
    held: tokio::sync::Mutex<Option<Held>>,
}

impl OwnerKeys {
    /// The client that acts for `session`'s owner: the owner key while Gateway grants one, else `machine`. One call at
    /// a time asks Gateway; the others wait for its key.
    pub(crate) async fn client(
        &self,
        machine: &Client,
        gateway: &str,
        session: &str,
        secrets: Option<&HistorySecrets>,
        now_ms: i64,
    ) -> Client {
        let mut held = self.held.lock().await;
        if let Some(kept) = held
            .as_ref()
            .filter(|kept| kept.session == session && now_ms < kept.until_ms)
        {
            return kept.client.clone().unwrap_or_else(|| machine.clone());
        }
        let body = agent_routes::tools_token_body(Some(session));
        let answer = machine.post(agent_routes::AGENT_TOOLS_TOKEN_PATH, body).await;
        let granted = answer
            .as_ref()
            .ok()
            .and_then(|answer| Some((owner_key(session, answer)?, used_until(answer, now_ms))));
        let fresh = match granted {
            Some((key, until_ms)) => {
                if let Some(secrets) = secrets {
                    secrets.remember([key.as_str()]);
                }
                let client = Client::new(crate::gateway::client_options(gateway, Some(key)));
                Held {
                    session: session.to_string(),
                    client: Some(client),
                    until_ms,
                }
            }
            None => {
                eprintln!(
                    "nexus-host: cloud session {session}: Gateway gave no owner key ({}); subsessions use the machine's token",
                    outcome(&answer)
                );
                Held {
                    session: session.to_string(),
                    client: None,
                    until_ms: machine_until(&answer, now_ms),
                }
            }
        };
        let client = fresh.client.clone().unwrap_or_else(|| machine.clone());
        *held = Some(fresh);
        client
    }

    /// Drops the held key, so the next call asks Gateway again: Gateway answered 401 to it.
    pub(crate) async fn forget(&self) {
        *self.held.lock().await = None;
    }
}

/// What Gateway answered, for the log: never the key.
fn outcome(answer: &Result<Value, Error>) -> String {
    match answer {
        Ok(_) => "a key without the owner grant".into(),
        Err(Error::Core(error)) => format!(
            "HTTP {}{}",
            error.status,
            error.code.as_deref().map(|code| format!(" {code}")).unwrap_or_default()
        ),
        Err(Error::Transport(_)) => "Gateway unreachable".into(),
    }
}

/// Gateway's session routes for a cloud machine's subsessions, on the owner key of the machine's own session where
/// Gateway grants one ([`OwnerKeys`]). Without a held session, the machine's token.
#[derive(Clone)]
pub(crate) struct OwnerSessions {
    pub(crate) keys: Arc<OwnerKeys>,
    pub(crate) machine: Client,
    pub(crate) gateway: String,
    pub(crate) runners: Arc<SessionRunners>,
    pub(crate) secrets: Option<HistorySecrets>,
}

impl OwnerSessions {
    async fn routes(&self) -> GatewaySessions {
        let client = match self.runners.machine_session().await {
            Some(session) => {
                let now = crate::gateway::now_ms();
                self.keys
                    .client(&self.machine, &self.gateway, &session, self.secrets.as_ref(), now)
                    .await
            }
            None => self.machine.clone(),
        };
        GatewaySessions::new(client)
    }

    /// Runs `call` on the routes, and drops the key when Gateway answers 401.
    fn run<T: Send + 'static>(
        &self,
        call: impl FnOnce(GatewaySessions) -> BoxFuture<'static, Result<T, CloudRefusal>> + Send + 'static,
    ) -> BoxFuture<'static, Result<T, CloudRefusal>> {
        let this = self.clone();
        Box::pin(async move {
            let answer = call(this.routes().await).await;
            if answer.as_ref().err().is_some_and(|refusal| refusal.status == 401) {
                this.keys.forget().await;
            }
            answer
        })
    }
}

impl CloudSessions for OwnerSessions {
    fn start(&self, start: CloudStart) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        self.run(move |routes| routes.start(start))
    }

    fn read(&self, id: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        self.run(move |routes| routes.read(id))
    }

    fn message(&self, id: String, text: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        self.run(move |routes| routes.message(id, text))
    }

    fn stop(&self, id: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        self.run(move |routes| routes.stop(id))
    }

    fn history(&self, machine: String, thread: String) -> BoxFuture<'static, Result<Value, CloudRefusal>> {
        self.run(move |routes| routes.history(machine, thread))
    }
}

#[cfg(test)]
#[path = "owner_key_tests.rs"]
mod tests;
