//! Typed Gateway operations that every front door shares: the CLI, the MCP server and Nexus for desktop.
//!
//! An operation is one operation of Gateway's contract (`openapi.json`), named by its `operationId`. It takes typed
//! arguments and builds its own request, so no front door writes the path itself. The CLI fills the arguments from
//! its flags. The MCP server fills them from a tool call's arguments ([`read_path`]), and keeps its generic request
//! for any tool that has no operation here yet. A test checks each operation against the contract.
//!
//! Only reads live here so far. Each one moves here when a front door needs it, one at a time.

use serde_json::Value;

use crate::url::enc;

/// `listTeams`: the organization's teams, `GET /v1/teams`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListTeams {
    /// The teams as a tree, with their members and pending invitations (`tree=1`).
    pub tree: bool,
    /// How deep the tree goes, from 1.
    pub depth: Option<u64>,
    /// At most this many teams, 1 to 500.
    pub limit: Option<u64>,
    /// The page after this cursor.
    pub cursor: Option<String>,
}

impl ListTeams {
    pub const OPERATION: &'static str = "listTeams";

    pub fn path(&self) -> String {
        with_query(
            crate::org_teams::TEAMS,
            &[
                ("tree", self.tree.then(|| "1".to_string())),
                ("depth", self.depth.map(|depth| depth.to_string())),
                ("limit", self.limit.map(|limit| limit.to_string())),
                ("cursor", self.cursor.clone()),
            ],
        )
    }

    /// From an MCP tool call's arguments. `None` when one is not of the contract's type: the caller sends the
    /// arguments as they are, and Gateway answers.
    pub fn from_args(args: &Value) -> Option<Self> {
        Some(Self {
            tree: match text(&args["tree"])? {
                None => false,
                Some(tree) if tree == "1" => true,
                Some(_) => return None,
            },
            depth: count(&args["depth"])?,
            limit: count(&args["limit"])?,
            cursor: text(&args["cursor"])?,
        })
    }
}

/// Which models [`ListModels`] lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelStatus {
    /// The ones the organization's policies allow. Gateway's default.
    Allowed,
    /// Every model, including the ones Gateway no longer supports.
    All,
    /// Only the models Gateway supports.
    Supported,
    /// The models announced but not served yet.
    ComingSoon,
}

impl ModelStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ModelStatus::Allowed => "allowed",
            ModelStatus::All => "all",
            ModelStatus::Supported => "supported",
            ModelStatus::ComingSoon => "coming_soon",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Allowed, Self::All, Self::Supported, Self::ComingSoon]
            .into_iter()
            .find(|status| status.as_str() == text)
    }
}

/// `listModels`: the model catalogue, `GET /v1/models`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListModels {
    pub status: Option<ModelStatus>,
    /// Apply this team's policies, not only the organization's.
    pub team: Option<String>,
}

impl ListModels {
    pub const OPERATION: &'static str = "listModels";

    pub fn path(&self) -> String {
        with_query(
            "/v1/models",
            &[
                ("status", self.status.map(|status| status.as_str().to_string())),
                ("team", self.team.clone()),
            ],
        )
    }

    /// From an MCP tool call's arguments, as [`ListTeams::from_args`].
    pub fn from_args(args: &Value) -> Option<Self> {
        Some(Self {
            status: match text(&args["status"])? {
                None => None,
                Some(status) => Some(ModelStatus::parse(&status)?),
            },
            team: text(&args["team"])?,
        })
    }
}

/// The path of the read a tool call stands for, when the tool is an operation here and its arguments have the
/// contract's types. `None` otherwise: the MCP server builds the request itself.
pub fn read_path(operation: &str, args: &Value) -> Option<String> {
    match operation {
        ListTeams::OPERATION => ListTeams::from_args(args).map(|op| op.path()),
        ListModels::OPERATION => ListModels::from_args(args).map(|op| op.path()),
        _ => None,
    }
}

/// `path?name=value&…`, each encoded as `encodeURIComponent` does, empty values left out.
fn with_query(path: &str, query: &[(&str, Option<String>)]) -> String {
    let pairs: Vec<String> = query
        .iter()
        .filter_map(|(name, value)| {
            let value = value.as_deref().filter(|value| !value.is_empty())?;
            Some(format!("{}={}", enc(name), enc(value)))
        })
        .collect();
    match pairs.is_empty() {
        true => path.to_string(),
        false => format!("{path}?{}", pairs.join("&")),
    }
}

/// A text argument: `Some(None)` when absent or empty, `None` when it is not text.
fn text(value: &Value) -> Option<Option<String>> {
    match value {
        Value::Null => Some(None),
        Value::String(text) if text.is_empty() => Some(None),
        Value::String(text) => Some(Some(text.clone())),
        _ => None,
    }
}

/// A count argument, as a number or as its digits: `Some(None)` when absent or empty, `None` when it is not one.
/// Zero is left to Gateway, which answers it.
fn count(value: &Value) -> Option<Option<u64>> {
    let count = match value {
        Value::Null => return Some(None),
        Value::String(text) if text.is_empty() => return Some(None),
        // Digits as the number writes them, so the request keeps the agent's text: "07" is left to Gateway.
        Value::String(text) if !text.starts_with('0') && text.bytes().all(|b| b.is_ascii_digit()) => {
            text.parse().ok()?
        }
        Value::Number(number) => number.as_u64()?,
        _ => return None,
    };
    (count > 0).then_some(Some(count))
}

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
