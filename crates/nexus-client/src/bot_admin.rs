//! Gateway's admin routes for bots: the organization's company bots, and the Bots policy's typed shape. The policy's
//! path is [`crate::bots::policy`]. Each answer has a typed shape, as Gateway's contract defines it, read leniently.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bots::BotTrustLevel;
use crate::lenient::objects;
use crate::url::search;

/// `GET`: the organization's company bots, for owners and admins ([`AdminBotList`]). Spend is summed over the last
/// `days` (1..=365); None takes Gateway's default (30).
pub fn org_bots(days: Option<u32>) -> String {
    let days = days.map(|days| days.clamp(1, 365).to_string());
    format!("/v1/orgs/bots{}", search(&[("days", days)]))
}

/// One company bot in the admins' view. Money is in micros of US dollars.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AdminBot {
    pub id: String,
    pub name: String,
    /// The id of the person who made it.
    pub created_by: String,
    pub created_at: String,
    /// What its runs spent since the list's `windowStart`.
    pub spend_window_micros: u64,
    pub spend_total_micros: u64,
    pub last_run_at: Option<String>,
    /// No run started in the last 30 days.
    pub idle: bool,
    /// Its last run, or its creation when it never ran. Only when `idle`.
    pub idle_since: Option<String>,
}

/// `GET /v1/orgs/bots`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AdminBotList {
    pub window_start: String,
    #[serde(deserialize_with = "objects")]
    pub bots: Vec<AdminBot>,
}

/// Whose policy it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyScope {
    #[default]
    Organization,
    Team,
    #[serde(other)]
    Unknown,
}

/// The three items of a Bots policy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PolicyItems {
    /// Personal bots on or off, Nexus included. Company bots are not affected.
    pub enabled: bool,
    /// The highest trust a bot may have.
    pub trust_cap: BotTrustLevel,
    /// Whether a bot may message another person's bots or sessions.
    pub cross_owner_messaging: bool,
}

/// `GET /v1/policies/bots` and the `PUT` answer: the organization's policy, or a team's.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BotsPolicy {
    pub scope: PolicyScope,
    /// The team's slug, for a team's policy.
    pub team: Option<String>,
    #[serde(flatten)]
    pub own: PolicyItems,
    /// True while nobody chose: every item is its default.
    pub default: bool,
    /// What applies once the organization's policy and the defaults are combined. For a team, the strictest of the
    /// organization's and its own, item by item.
    #[serde(deserialize_with = "crate::lenient::optional_object")]
    pub effective: Option<PolicyItems>,
}

/// `PUT /v1/policies/bots`: change the policy a field at a time.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetBotsPolicy {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust_cap: Option<BotTrustLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cross_owner_messaging: Option<bool>,
}

/// Read `GET /v1/orgs/bots`. A bot without an id is dropped.
pub fn read_org_bots(answer: &Value) -> AdminBotList {
    let mut list = crate::lenient::read::<AdminBotList>(answer);
    list.bots.retain(|bot| !bot.id.is_empty());
    list
}

/// Read a Bots policy. None when the answer is not one (no `scope`).
pub fn read_policy(answer: &Value) -> Option<BotsPolicy> {
    answer.get("scope")?;
    crate::lenient::object(answer)
}

#[cfg(test)]
#[path = "bot_admin_tests.rs"]
mod tests;
