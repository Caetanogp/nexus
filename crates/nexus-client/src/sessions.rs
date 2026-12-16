//! Gateway's sessions (`/v1/sessions`): a session that runs on a cloud machine or on one of the person's computers.
//! One typed [`Session`] and the calls every client makes. Each path is named once in [`crate::agent_routes`].

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agent_routes;
use crate::url::enc;
use crate::{Client, CoreError, Error, Method, Result};

/// A session's state, as Gateway keeps it. A state this client does not know reads as [`State::Starting`], so a wait
/// goes on rather than failing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Stopped,
    Failed,
    #[default]
    #[serde(other)]
    Starting,
}

impl State {
    /// `stopped` and `failed` are final.
    pub fn ended(self) -> bool {
        matches!(self, State::Stopped | State::Failed)
    }
}

/// Where a session runs: `cloud` (its own machine) or `local` (one of the person's computers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Location {
    Cloud,
    Local,
    /// A place this client does not know.
    #[serde(other)]
    Other,
}

/// A thing Gateway names by its id: a session's machine (`cm_…`) or computer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Ref {
    pub id: String,
}

/// Who started a session: `session` (another session), or the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartedBy {
    pub kind: String,
    pub id: String,
}

impl StartedBy {
    pub fn session(id: impl Into<String>) -> StartedBy {
        StartedBy {
            kind: "session".into(),
            id: id.into(),
        }
    }
}

/// A session as Gateway answers it. The fields a client reads; the rest of Gateway's answer is dropped.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    /// `cs_` and 40 hex digits ([`valid_id`]).
    pub id: String,
    pub state: State,
    pub title: Option<String>,
    pub error: Option<String>,
    /// GitHub `owner/name`.
    pub repo: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    /// `nexus` (Nexus credits) or `plan` (the person's own plan).
    pub payer: Option<String>,
    /// The session's thread on its machine or computer, once its agent started.
    pub thread_id: Option<String>,
    pub location: Option<Location>,
    /// Its cloud machine. Kept whole: a desktop saves it as one of its machines.
    pub machine: Option<Value>,
    /// The computer that runs a local session.
    pub computer: Option<Ref>,
    pub started_by: Option<StartedBy>,
    /// The session that started it, the first session of its tree, and how deep it is (0 for a first session).
    pub parent_session_id: Option<String>,
    pub root_session_id: Option<String>,
    pub depth: Option<u32>,
    /// On a start's answer only: the creation id Gateway keeps for the session's thread while it waits for the app to
    /// start the thread itself with the first message's attachments. None: Gateway starts it, so the app must not.
    pub app_creation_id: Option<String>,
}

impl Session {
    /// Its cloud machine's id, when Gateway names one.
    pub fn machine_id(&self) -> Option<&str> {
        self.machine.as_ref()?.get("id")?.as_str()
    }

    /// Whether it ended before its agent started, or after.
    pub fn ended(&self) -> bool {
        self.state.ended()
    }
}

/// A session id: `cs_` and 40 lowercase hex digits, as Gateway makes them. Nothing else goes in a path.
pub fn valid_id(id: &str) -> bool {
    id.strip_prefix("cs_")
        .is_some_and(|rest| rest.len() == 40 && rest.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// A session from Gateway's answer. An answer that is not a session, or names no valid id, is an error.
pub fn session_of(answer: Value) -> Result<Session> {
    let mut session: Session = serde_json::from_value(answer).map_err(|error| unknown(&error.to_string()))?;
    if !valid_id(&session.id) {
        return Err(unknown("no session id"));
    }
    for field in [
        &mut session.title,
        &mut session.error,
        &mut session.repo,
        &mut session.agent,
        &mut session.model,
        &mut session.payer,
        &mut session.thread_id,
        &mut session.parent_session_id,
        &mut session.root_session_id,
    ] {
        *field = text(field.take());
    }
    Ok(session)
}

/// A text from Gateway, trimmed. A blank one is none: Gateway sends `null` for a value it has none of, and a blank
/// text is never a value, so a blank `threadId` must not read as a started agent.
fn text(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn unknown(why: &str) -> Error {
    Error::from(CoreError {
        status: 0,
        message: format!("Nexus answered a session in an unknown form: {why}."),
        code: None,
        interval: None,
        details: None,
    })
}

fn checked(id: &str) -> Result<&str> {
    if valid_id(id) {
        Ok(id)
    } else {
        Err(unknown(&format!("{id:?} is not a session id")))
    }
}

/// `POST /v1/sessions` with `body`, under its idempotency `key`, and `headers` (a GitHub token). A resend with the
/// same key answers the same session.
pub async fn start(client: &Client, body: Value, key: &str, headers: &[(String, String)]) -> Result<Session> {
    let mut extra = vec![("idempotency-key".to_string(), key.to_string())];
    extra.extend_from_slice(headers);
    session_of(
        client
            .call_with(Method::POST, agent_routes::CLOUD_SESSIONS, &extra, Some(body))
            .await?,
    )
}

/// `GET /v1/sessions/{id}`.
pub async fn get(client: &Client, id: &str) -> Result<Session> {
    session_of(client.get(&agent_routes::session(checked(id)?)).await?)
}

/// `GET /v1/sessions`: the person's sessions, newest first. A row that is not a session is left out.
pub async fn list(client: &Client) -> Result<Vec<Session>> {
    Ok(rows(&client.get(agent_routes::CLOUD_SESSIONS).await?))
}

/// `GET /v1/sessions?parent={id}`: the sessions session `id` started.
pub async fn children(client: &Client, id: &str) -> Result<Vec<Session>> {
    let path = format!("{}?parent={}", agent_routes::CLOUD_SESSIONS, enc(checked(id)?));
    Ok(rows(&client.get(&path).await?))
}

/// The sessions of a `{ "sessions": [...] }` answer.
pub fn rows(answer: &Value) -> Vec<Session> {
    answer["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| session_of(row.clone()).ok())
        .collect()
}

/// `POST /v1/sessions/{id}/messages` `{ "text" }`.
pub async fn message(client: &Client, id: &str, text: &str) -> Result<Session> {
    let path = agent_routes::session_messages(checked(id)?);
    session_of(client.post(&path, json!({ "text": text })).await?)
}

/// `POST /v1/sessions/{id}/stop`. A stop of an ended session changes nothing.
pub async fn stop(client: &Client, id: &str) -> Result<Session> {
    let path = agent_routes::session_stop(checked(id)?);
    session_of(client.call(Method::POST, &path, None).await?)
}

/// One page of the events machine `machine` stored for `thread`: `query` is the page's `after`, `before` and `limit`.
/// Reading it never wakes the machine.
pub async fn history_page(client: &Client, machine: &str, thread: &str, query: &str) -> Result<Value> {
    client
        .get(&format!(
            "{}?{query}",
            agent_routes::cloud_history_events(machine, thread)
        ))
        .await
}

#[cfg(test)]
#[path = "sessions_tests.rs"]
mod tests;
