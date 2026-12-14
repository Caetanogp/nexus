//! Gateway's bot trigger routes: what wakes a bot. Each path is named once here, and each answer has a typed shape, as
//! Gateway's contract defines it. The shapes read leniently, as [`crate::bots`] does.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bots::one;
use crate::lenient::objects;
use crate::url::segment;

/// `GET`: one bot's triggers ([`BotTriggerList`]). `POST` a [`BotTriggerRequest`]: add one, answered with the
/// [`BotTrigger`].
pub fn triggers(bot_id: &str) -> String {
    format!("{}/triggers", one(bot_id))
}

/// `PUT` a [`BotTriggerRequest`]: replace one trigger, answered with it. `DELETE`: remove it.
pub fn trigger(bot_id: &str, trigger_id: &str) -> String {
    format!("{}/{}", triggers(bot_id), segment(trigger_id))
}

/// What wakes a bot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerKind {
    /// A schedule: [`TriggerSchedule`].
    Time,
    Github,
    Slack,
    Linear,
    /// Only by hand.
    #[default]
    Manual,
    Webhook,
    /// An @-mention.
    Mention,
    #[serde(other)]
    Unknown,
}

/// A `time` trigger's schedule: every `every_seconds` (600 or more) or a `cron` line, in `timezone` (an IANA name).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TriggerSchedule {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    pub timezone: String,
}

/// Where a report nobody asked for goes. The owner's Nexus when absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerReportTo {
    Slack,
    Nexus,
    #[serde(other)]
    Unknown,
}

/// One trigger, as Gateway lists it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BotTrigger {
    pub id: String,
    pub bot_id: String,
    pub kind: TriggerKind,
    /// What the bot does when it wakes.
    pub prompt: String,
    #[serde(deserialize_with = "crate::lenient::optional_object")]
    pub schedule: Option<TriggerSchedule>,
    /// Which events of `kind` match: every field of it must be in the event's payload.
    pub filter: Option<Value>,
    pub report_to: Option<TriggerReportTo>,
    pub max_runs_per_day: Option<u32>,
    /// Who may wake it from outside. Empty: only the owner.
    #[serde(deserialize_with = "crate::lenient::strings")]
    pub allowed_senders: Vec<String>,
    pub enabled: bool,
}

/// `GET /v1/bots/{id}/triggers`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct BotTriggerList {
    #[serde(default, deserialize_with = "objects")]
    pub triggers: Vec<BotTrigger>,
}

/// `POST /v1/bots/{id}/triggers` and `PUT .../triggers/{triggerId}`. Fields left None take Gateway's defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTriggerRequest {
    pub kind: TriggerKind,
    /// 1 to 4000 characters.
    pub prompt: String,
    /// A `time` trigger's, and only its.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<TriggerSchedule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_to: Option<TriggerReportTo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_runs_per_day: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allowed_senders: Vec<String>,
    /// `true` when None.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

impl BotTrigger {
    /// The request that saves this trigger as it is, for a `PUT` that changes one field (its switch, its prompt).
    pub fn request(&self) -> BotTriggerRequest {
        BotTriggerRequest {
            kind: self.kind,
            prompt: self.prompt.clone(),
            schedule: self.schedule.clone(),
            filter: self.filter.clone(),
            report_to: self.report_to,
            max_runs_per_day: self.max_runs_per_day,
            allowed_senders: self.allowed_senders.clone(),
            enabled: Some(self.enabled),
        }
    }
}

/// Read `GET /v1/bots/{id}/triggers`. A trigger without an id is dropped.
pub fn read_triggers(answer: &Value) -> Vec<BotTrigger> {
    let mut triggers = crate::lenient::read::<BotTriggerList>(answer).triggers;
    triggers.retain(|trigger| !trigger.id.is_empty());
    triggers
}

/// Read one trigger (`POST` and `PUT` answer with it). None when it does not read.
pub fn read_trigger(answer: &Value) -> Option<BotTrigger> {
    crate::lenient::object::<BotTrigger>(answer).filter(|trigger| !trigger.id.is_empty())
}

#[cfg(test)]
#[path = "bot_triggers_tests.rs"]
mod tests;
