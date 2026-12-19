//! Reads through a connector that Desktop's bot trigger form makes: the Slack channels a Slack trigger can watch, and
//! the Linear teams a Linear trigger can watch. Each path is named once here, beside
//! [`crate::connectors::LINEAR_ISSUES_READ`]'s kind; each request and answer has a typed shape. The answers read
//! leniently, as [`crate::connectors`] does: a missing or mistyped field reads as absent, and a list item that is not
//! an object is dropped.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::lenient::{lenient, objects, strings};

/// `POST` a [`SlackChannelsRequest`]: one page of the channels Nexus's Slack connector sees ([`SlackChannels`]).
pub const SLACK_CHANNELS_READ: &str = "/v1/connectors/slack/channels/read";

/// The most channels one page of [`SLACK_CHANNELS_READ`] gives.
pub const SLACK_CHANNELS_PAGE: u32 = 200;

/// The body of [`SLACK_CHANNELS_READ`]. Fields left None take Gateway's defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SlackChannelsRequest {
    /// 1 to [`SLACK_CHANNELS_PAGE`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// The previous page's `next`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// One page of [`SLACK_CHANNELS_READ`]. `next` names the next page, None at the last one.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct SlackChannels {
    #[serde(default, deserialize_with = "objects")]
    pub channels: Vec<SlackChannel>,
    #[serde(default, deserialize_with = "lenient")]
    pub next: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub truncated: Option<bool>,
    /// The scopes the connector lacks to see more.
    #[serde(default, deserialize_with = "strings")]
    pub missing_scopes: Vec<String>,
}

/// One conversation of [`SlackChannels`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct SlackChannel {
    /// Slack's id, such as `C024BE91L`: what a Slack event carries, so what a trigger's filter names.
    #[serde(default, deserialize_with = "lenient")]
    pub id: String,
    #[serde(default, deserialize_with = "lenient")]
    pub name: String,
    #[serde(default, deserialize_with = "lenient")]
    pub topic: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub purpose: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub is_private: Option<bool>,
    /// A direct message.
    #[serde(default, deserialize_with = "lenient")]
    pub is_im: Option<bool>,
    /// A group direct message.
    #[serde(default, deserialize_with = "lenient")]
    pub is_mpim: Option<bool>,
}

impl SlackChannel {
    /// A channel with an id, not a direct message.
    pub fn is_channel(&self) -> bool {
        !self.id.is_empty() && self.is_im != Some(true) && self.is_mpim != Some(true)
    }
}

/// Read one page of [`SLACK_CHANNELS_READ`].
pub fn read_slack_channels(answer: &Value) -> SlackChannels {
    crate::lenient::read(answer)
}

/// `POST` a [`LinearTeamsRequest`]: one page of the Linear teams Nexus's Linear connector sees ([`LinearTeams`]).
pub const LINEAR_TEAMS_READ: &str = "/v1/connectors/linear/teams/read";

/// The most teams one page of [`LINEAR_TEAMS_READ`] gives.
pub const LINEAR_TEAMS_PAGE: u32 = 50;

/// The body of [`LINEAR_TEAMS_READ`]. Fields left None take Gateway's defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LinearTeamsRequest {
    /// 1 to [`LINEAR_TEAMS_PAGE`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first: Option<u32>,
    /// The previous page's `next`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// One page of [`LINEAR_TEAMS_READ`]. `next` names the next page, None at the last one.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct LinearTeams {
    #[serde(default, deserialize_with = "objects")]
    pub teams: Vec<LinearTeam>,
    #[serde(default, deserialize_with = "lenient")]
    pub next: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub truncated: Option<bool>,
}

/// One team of [`LinearTeams`]. Its workflow states are left out: no form reads them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct LinearTeam {
    /// Linear's id: what a Linear issue event carries as `teamId`.
    #[serde(default, deserialize_with = "lenient")]
    pub id: String,
    /// The issue prefix, such as `ENG`.
    #[serde(default, deserialize_with = "lenient")]
    pub key: String,
    #[serde(default, deserialize_with = "lenient")]
    pub name: String,
}

/// Read one page of [`LINEAR_TEAMS_READ`].
pub fn read_linear_teams(answer: &Value) -> LinearTeams {
    crate::lenient::read(answer)
}

#[cfg(test)]
#[path = "connector_reads_tests.rs"]
mod tests;
