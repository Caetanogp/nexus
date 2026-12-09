//! Gateway's routes for what the organization spends: the spend figures, the calls behind them, the usage reports and
//! the budgets.
//!
//! Each path is named once here. The caller adds its own query string, built and encoded as it always was, and sends
//! the call with its own transport. A segment is encoded with [`segment`], as the usage page always encoded its own.

use crate::url::segment;

/// `GET`: this month's spend and what is left.
pub const SPEND: &str = "/v1/spend";
/// `GET`: the calls behind the spend. The caller adds `?from=...`.
pub const CALLS: &str = "/v1/spend/calls";
/// `GET`: every call the filters match, as a file. The caller adds the format (`.csv`, `.jsonl`) and the filters.
pub const CALLS_EXPORT: &str = "/v1/spend/calls/export";
/// `GET`: the usage report. The caller adds `?groupBy=...`.
pub const USAGE: &str = "/v1/analytics/usage";
/// `GET`: the usage report, as a file. The caller adds the format and the filters.
pub const USAGE_EXPORT: &str = "/v1/analytics/usage/export";
/// `GET`: which agents were used. The caller adds `?from=...`.
pub const AGENTS: &str = "/v1/analytics/agents";
/// `GET`: agent sessions started per day, with their outcomes. The caller adds `?from=...&groupBy=...`.
pub const AGENT_SESSIONS: &str = "/v1/analytics/agents/sessions";
/// `GET`: agent usage on people's own plans, as the agents reported it. The caller adds `?from=...&groupBy=...`.
pub const AGENT_SUBSCRIPTION: &str = "/v1/analytics/agents/subscription";
/// `GET`: the organization's Nexus Cloud machines and hours (owners and admins). The caller adds `?from=...`.
pub const CLOUD_USAGE: &str = "/v1/analytics/cloud";
/// `GET`: what the organization shared, counted (owners and admins). The caller adds `?from=...`.
pub const ARTIFACT_USAGE: &str = "/v1/analytics/artifacts";
/// `GET`: the organization's budgets.
pub const BUDGETS: &str = "/v1/budgets";
/// `PUT`: the monthly limit every person gets (`monthlyUsdDecimal`, or `monthlyUsd: null` to clear it).
pub const PERSON_DEFAULT_BUDGET: &str = "/v1/budgets/person-default";
/// `GET`: this person's own budget.
pub const OWN_BUDGET: &str = "/v1/people/me/budget";

/// `GET`: one call, in full.
pub fn call(id: &str) -> String {
    format!("{CALLS}/{}", segment(id))
}

/// `PUT`: one person's own monthly limit.
pub fn person_budget(user_id: &str) -> String {
    format!("/v1/people/{}/budget", segment(user_id))
}

/// `PUT`: let one person manage limits.
pub fn limit_manager(user_id: &str) -> String {
    format!("{BUDGETS}/limit-managers/{}", segment(user_id))
}

#[cfg(test)]
#[path = "spend_tests.rs"]
mod tests;
