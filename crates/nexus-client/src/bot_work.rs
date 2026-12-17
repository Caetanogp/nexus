//! Gateway's routes that set a bot to work or change it: a run started by hand, its worker sessions, a message from
//! one bot to another, an edit and a delete. Each path is named once here, and each answer has a typed shape, as
//! Gateway's contract defines it. The shapes read leniently, as [`crate::bots`] does.
//!
//! Some of these routes are mounted before their work is: Gateway answers 501 (`not_ported`) until it is.
//! [`not_served`] tells a client when to show "not available yet" instead of an error.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bots::{BotAudience, BotEffort, BotGrants, BotLimits, BotPays, BotRunsOn, BotTone, BotTrustLevel, one};
use crate::lenient::objects;
use crate::url::{search, segment};

/// Whether an answer's status means the route is not there for this sign-in: not mounted (404 as an unknown path,
/// or 405 where a neighbour's route catches it) or mounted but not built yet (501). The caller asks only routes under
/// a bot that it just read, so a 404 here is the route, not the bot.
pub fn not_served(status: u16) -> bool {
    matches!(status, 404 | 405 | 501)
}

/// `POST` a [`StartBotRunRequest`]: start a run by hand, answered with the run (`crate::bots::BotRun`). Refused
/// (409, 429) while the bot is paused, off by policy, or out of runs for the hour.
pub fn start_run(bot_id: &str) -> String {
    format!("{}/runs", one(bot_id))
}

/// `POST`: take back a run that still waits, answered with the run. Refused (409) once it started.
pub fn cancel_run(bot_id: &str, run_id: &str) -> String {
    format!("{}/{}/cancel", start_run(bot_id), segment(run_id))
}

/// `POST /v1/bots/{id}/runs`. No prompt runs the bot's job as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StartBotRunRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

/// `GET`: one bot's worker sessions ([`BotWorkerList`]), the open ones unless `all`. `POST` a
/// [`StartBotWorkerRequest`]: start one for the bot's running run.
pub fn workers(bot_id: &str, all: bool) -> String {
    let state = all.then(|| "all".to_string());
    format!("{}/workers{}", one(bot_id), search(&[("state", state)]))
}

/// One worker session a bot's run started.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BotWorker {
    pub session_id: String,
    pub run_id: String,
    pub open: bool,
}

/// `GET /v1/bots/{id}/workers`: newest run first.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct BotWorkerList {
    #[serde(default, deserialize_with = "objects")]
    pub workers: Vec<BotWorker>,
}

/// `POST /v1/bots/{id}/workers`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartBotWorkerRequest {
    pub project: String,
    pub prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The session asking. A worker of the bot is refused: workers can't start workers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_session_id: Option<String>,
}

/// `POST` a [`SendBotMessageRequest`]: a message to bot `bot_id` from one of the person's bots, answered with the
/// [`BotMessage`].
pub fn messages(bot_id: &str) -> String {
    format!("{}/messages", one(bot_id))
}

/// `POST /v1/bots/{id}/messages`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendBotMessageRequest {
    pub text: String,
    /// One of the person's bots; their Nexus when None.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_bot_id: Option<String>,
    /// One of the sender's runs: the message goes one hop further on its chain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

/// What a message is sent to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageTarget {
    #[default]
    Bot,
    Session,
    #[serde(other)]
    Unknown,
}

/// One message between bots. `hop` counts the hand-offs on its chain.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BotMessage {
    pub id: String,
    pub from_bot_id: String,
    pub to_kind: MessageTarget,
    pub to_id: String,
    pub text: String,
    pub chain_id: String,
    pub hop: u32,
    /// Another person's bot: it waits for that person's yes.
    pub needs_owner_ok: bool,
    pub created_at: String,
}

/// `PATCH /v1/bots/{id}` (`crate::bots::one`): change a bot, a field at a time. Fields left None stay as they are;
/// a `Some(None)` clears one that can be cleared.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateBotRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<Option<String>>,
    /// `Some(None)` goes back to the agent's default reasoning.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<Option<BotEffort>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fast: Option<bool>,
    /// The coding agent. Gateway clears a model the new agent can't run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runs_on: Option<BotRunsOn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projects: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connectors: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audience: Option<BotAudience>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust: Option<BotTrustLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limits: Option<BotLimits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grants: Option<BotGrants>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<Option<BotTone>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub greeting: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    /// Who pays for the bot's next runs. Gateway refuses `Plan` for a company bot (400).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pays: Option<BotPays>,
}

/// Read `GET /v1/bots/{id}/workers`. A worker without a session id is dropped.
pub fn read_workers(answer: &Value) -> Vec<BotWorker> {
    let mut workers = crate::lenient::read::<BotWorkerList>(answer).workers;
    workers.retain(|worker| !worker.session_id.is_empty());
    workers
}

/// Read a sent message. None when it does not read.
pub fn read_message(answer: &Value) -> Option<BotMessage> {
    crate::lenient::object::<BotMessage>(answer).filter(|message| !message.id.is_empty())
}

/// Whether `DELETE /v1/bots/{id}` answered that the bot is gone (`{"id", "deleted": true}`).
pub fn read_deleted(answer: &Value) -> bool {
    answer.get("deleted").and_then(Value::as_bool) == Some(true)
}

#[cfg(test)]
#[path = "bot_work_tests.rs"]
mod tests;
