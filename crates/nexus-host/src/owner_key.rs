//! The key a cloud machine's host starts, reads, messages and stops cloud subsessions with: a key that acts for the
//! session's owner. The machine's own token never goes to these routes.
//!
//! The machine's token acts only on its own machine, so Gateway refuses it every owner route (403
//! `machine_token_scope`). The host asks Gateway for the tools key of the machine's own cloud session
//! (`/v1/agents/tools-token`). Gateway says `owner: true` when that key may use the owner's session routes inside the
//! session's tree.
//!
//! A request that failed on the way (Gateway unreachable, or a 5xx) goes again, [`MINT_TRIES`] times in all. When it
//! still fails, or the host holds no session yet, the agent hears a temporary refusal ([`OWNER_PENDING`]) and may try
//! again. Gateway's own answer without the grant is a refusal too ([`OWNER_REFUSED`]), held for a minute.
//!
//! Gateway holds every limit: the tree, the owner's permissions, the child's mode. The host keeps the key in memory
//! until a minute before its `expiresAt`, and drops it when Gateway answers 401.

use std::sync::Arc;
use std::time::Duration;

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
/// How long Gateway's answer without an owner key holds before the host asks again.
const RETRY_MS: i64 = 60_000;
/// How many times the host sends a tools-token request that failed on the way.
const MINT_TRIES: usize = 3;
/// The wait before each further try.
#[cfg(not(test))]
const MINT_PAUSE: Duration = Duration::from_millis(500);
#[cfg(test)]
const MINT_PAUSE: Duration = Duration::from_millis(5);

/// What the agent hears when the host can't get the owner key now: Gateway did not answer, or the host holds no
/// session yet. It is temporary.
pub(crate) const OWNER_PENDING: &str = "Nexus couldn't confirm this session's owner yet; try again in a moment.";
/// The code of [`OWNER_PENDING`].
pub(crate) const OWNER_PENDING_CODE: &str = "owner_pending";
/// What the agent hears when Gateway answered without the owner grant.
pub(crate) const OWNER_REFUSED: &str =
    "Nexus did not let this session act for its owner, so it can't start or manage cloud sessions.";
/// The code of [`OWNER_REFUSED`].
pub(crate) const OWNER_REFUSED_CODE: &str = "owner_key_refused";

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

/// Whether a tools-token answer failed on the way, so the same request may go again: Gateway unreachable, or a 5xx.
pub(crate) fn failed_on_the_way(answer: &Result<Value, Error>) -> bool {
    match answer {
        Ok(_) => false,
        Err(Error::Core(error)) => error.status >= 500,
        Err(Error::Transport(_)) => true,
    }
}

/// What the agent hears after `answer` gave no owner key, and until when the host keeps that answer. Gateway's own
/// answer (a key without the grant, or a 4xx) is a refusal held for a minute. A failure on the way is temporary and
/// held for no time: the next call asks again.
pub(crate) fn no_key(answer: &Result<Value, Error>, now_ms: i64) -> (CloudRefusal, i64) {
    if failed_on_the_way(answer) {
        return (pending(), now_ms);
    }
    let refusal = CloudRefusal {
        status: 403,
        code: Some(OWNER_REFUSED_CODE.into()),
        message: OWNER_REFUSED.into(),
    };
    (refusal, now_ms + RETRY_MS)
}

fn pending() -> CloudRefusal {
    CloudRefusal {
        status: 503,
        code: Some(OWNER_PENDING_CODE.into()),
        message: OWNER_PENDING.into(),
    }
}

/// The answer held for a session: the owner key's client, or the refusal to give the agent.
struct Held {
    session: String,
    client: Result<Client, CloudRefusal>,
    until_ms: i64,
}

/// The owner key of the machine's session, asked for once and held until it is due.
#[derive(Default)]
pub(crate) struct OwnerKeys {
    held: tokio::sync::Mutex<Option<Held>>,
}

impl OwnerKeys {
    /// The client that acts for `session`'s owner, or the refusal the agent hears. `machine` only asks Gateway for
    /// the key. One call at a time asks Gateway; the others wait for its answer.
    pub(crate) async fn client(
        &self,
        machine: &Client,
        gateway: &str,
        session: &str,
        secrets: Option<&HistorySecrets>,
        now_ms: i64,
    ) -> Result<Client, CloudRefusal> {
        let mut held = self.held.lock().await;
        if let Some(kept) = held
            .as_ref()
            .filter(|kept| kept.session == session && now_ms < kept.until_ms)
        {
            return kept.client.clone();
        }
        let answer = mint(machine, session).await;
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
                    client: Ok(client),
                    until_ms,
                }
            }
            None => {
                eprintln!(
                    "nexus-host: cloud session {session}: Gateway gave no owner key ({}); subsessions wait for it",
                    outcome(&answer)
                );
                let (refusal, until_ms) = no_key(&answer, now_ms);
                Held {
                    session: session.to_string(),
                    client: Err(refusal),
                    until_ms,
                }
            }
        };
        let client = fresh.client.clone();
        *held = Some(fresh);
        client
    }

    /// Drops the held key, so the next call asks Gateway again: Gateway answered 401 to it.
    pub(crate) async fn forget(&self) {
        *self.held.lock().await = None;
    }
}

/// Asks Gateway for `session`'s tools key with the machine's token, again after a failure on the way.
async fn mint(machine: &Client, session: &str) -> Result<Value, Error> {
    let mut tries = 1;
    loop {
        let body = agent_routes::tools_token_body(Some(session));
        let answer = machine.post(agent_routes::AGENT_TOOLS_TOKEN_PATH, body).await;
        if tries >= MINT_TRIES || !failed_on_the_way(&answer) {
            return answer;
        }
        tries += 1;
        tokio::time::sleep(MINT_PAUSE).await;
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

/// Gateway's session routes for a cloud machine's subsessions, on the owner key of the machine's own session
/// ([`OwnerKeys`]). Never on the machine's token: Gateway refuses it these routes.
#[derive(Clone)]
pub(crate) struct OwnerSessions {
    pub(crate) keys: Arc<OwnerKeys>,
    pub(crate) machine: Client,
    pub(crate) gateway: String,
    pub(crate) runners: Arc<SessionRunners>,
    pub(crate) secrets: Option<HistorySecrets>,
}

impl OwnerSessions {
    /// The routes on the owner key, or the refusal the agent hears. A host that holds no session yet answers
    /// [`OWNER_PENDING`]: its session is taken when a turn starts.
    async fn routes(&self) -> Result<GatewaySessions, CloudRefusal> {
        let Some(session) = self.runners.machine_session().await else {
            eprintln!("nexus-host: a cloud subsession call before this host holds its session; it waits");
            return Err(pending());
        };
        let now = crate::gateway::now_ms();
        let client = self
            .keys
            .client(&self.machine, &self.gateway, &session, self.secrets.as_ref(), now)
            .await?;
        Ok(GatewaySessions::new(client))
    }

    /// Runs `call` on the routes, and drops the key when Gateway answers 401.
    fn run<T: Send + 'static>(
        &self,
        call: impl FnOnce(GatewaySessions) -> BoxFuture<'static, Result<T, CloudRefusal>> + Send + 'static,
    ) -> BoxFuture<'static, Result<T, CloudRefusal>> {
        let this = self.clone();
        Box::pin(async move {
            let answer = match this.routes().await {
                Ok(routes) => call(routes).await,
                Err(refusal) => return Err(refusal),
            };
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
