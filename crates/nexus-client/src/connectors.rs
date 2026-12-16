//! Gateway's connector routes: the catalogue, a person's connected accounts, and the organization's rules for them.
//!
//! Each path is named once here. Each answer has a typed shape. The caller sends the call with its own transport.
//! The shapes read the way the desktop's connectors page read the raw JSON: a field that is missing or has the wrong
//! type reads as absent, a list that is not a list reads as empty, and a list item that is not an object is dropped.
//! So an older or newer Gateway never fails a whole answer. Callers apply their own rules, such as trimming text.

use serde::Deserialize;
use serde::de::{DeserializeOwned, Deserializer};
use serde_json::Value;

use crate::lenient::{first_string, lenient, object, objects, optional_object, strings};
use crate::url::enc;

/// `GET`: the connectors the organization offers ([`Catalog`]).
pub const CATALOG: &str = "/v1/connectors";
/// `GET`: the person's connected accounts and the organization's ([`Connections`]).
pub const CONNECTIONS: &str = "/v1/connections";
/// `GET`: the repositories the person's own `github` connection reaches ([`GithubRepositories`]).
pub const GITHUB_REPOSITORIES: &str = "/v1/connections/github/repositories";
/// `GET`: who may use each connector ([`Availabilities`]). Owners and admins only.
pub const AVAILABILITY: &str = "/v1/policies/connectors";
/// `GET` and `PUT`: chat's master switch for connector writes ([`ChatWrites`]). Owners and admins only.
pub const CHAT_WRITES: &str = "/v1/policies/chat-writes";

/// `GET`: one connector, with each operation's effect ([`Detail`]).
pub fn connector(name: &str) -> String {
    format!("{CATALOG}/{}", enc(name))
}

/// `POST`: connect an account with a key form. Gateway answers with the new accounts ([`Connections`]).
pub fn connect(connector: &str) -> String {
    format!("{CONNECTIONS}/{}", enc(connector))
}

/// `DELETE`: disconnect one account ([`Disconnected`]). `org` picks the organization's account.
pub fn disconnect(connector: &str, account: &str, org: bool) -> String {
    let scope = if org { "?scope=org" } else { "" };
    format!("{CONNECTIONS}/{}/{}{scope}", enc(connector), enc(account))
}

/// `PUT`: set who may use one connector. Gateway answers with the saved [`Availability`].
pub fn availability(connector: &str) -> String {
    format!("{AVAILABILITY}/{}", enc(connector))
}

/// `POST`: start connecting an account through the connector's own sign-in page (`scope`).
pub fn oauth(connector: &str) -> String {
    format!("{CONNECTIONS}/{}/oauth", enc(connector))
}

/// One page of [`GITHUB_REPOSITORIES`]: `cursor` is the previous page's `nextCursor`.
pub fn github_repositories(cursor: Option<&str>) -> String {
    let search = crate::url::search(&[("cursor", cursor.map(str::to_string))]);
    format!("{GITHUB_REPOSITORIES}{search}")
}

/// `POST`: read Linear issues through the connector (`assignee`).
pub const LINEAR_ISSUES_READ: &str = "/v1/connectors/linear/issues/read";

/// Read an answer into its shape. An answer that is not an object reads as the empty shape.
pub fn read<T: DeserializeOwned + Default>(answer: &Value) -> T {
    crate::lenient::read(answer)
}

/// `GET /v1/connectors`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Catalog {
    #[serde(default, deserialize_with = "objects")]
    pub connectors: Vec<CatalogEntry>,
}

/// One connector of the [`Catalog`].
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct CatalogEntry {
    #[serde(default, deserialize_with = "lenient")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "objects")]
    pub operations: Vec<Operation>,
    /// Absent on an older Gateway, which offered every connector.
    #[serde(default, deserialize_with = "lenient")]
    pub offered: Option<bool>,
    /// Whether this person may use it.
    #[serde(default, deserialize_with = "member_access")]
    pub usable: MemberAccess,
    /// `user` and `org`: whose accounts it runs with.
    #[serde(default, deserialize_with = "strings")]
    pub connects: Vec<String>,
    /// The key form, as a JSON schema. Only an object counts.
    #[serde(default, deserialize_with = "optional_object")]
    pub form: Option<Form>,
    #[serde(default, deserialize_with = "lenient")]
    pub oauth: Option<bool>,
}

/// A connector's `usable`: absent or `true` is yes, `false` is no, anything else (`null` included) is unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MemberAccess {
    #[default]
    Usable,
    Unavailable,
    Unknown,
}

/// One operation of a connector, in the [`Catalog`] or its [`Detail`]. Only the detail carries `effect`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Operation {
    #[serde(default, deserialize_with = "lenient")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub summary: Option<String>,
    /// `mutate` when it changes something at the service.
    #[serde(default, deserialize_with = "lenient")]
    pub effect: Option<String>,
}

/// A key connector's form (`form`), a JSON schema.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Form {
    #[serde(default, deserialize_with = "strings")]
    pub required: Vec<String>,
    /// The inputs, in Gateway's order.
    #[serde(default, deserialize_with = "properties")]
    pub properties: Vec<(String, FormField)>,
}

/// One input of a [`Form`].
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct FormField {
    #[serde(default, deserialize_with = "lenient")]
    pub description: Option<String>,
    /// The first of `examples`, when it is a string: the input's placeholder.
    #[serde(rename = "examples", default, deserialize_with = "first_string")]
    pub example: Option<String>,
    /// The input is a secret: mask it.
    #[serde(rename = "x-nexus-secret", default, deserialize_with = "lenient")]
    pub secret: Option<bool>,
}

/// `GET /v1/connectors/{name}`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Detail {
    #[serde(default, deserialize_with = "objects")]
    pub operations: Vec<Operation>,
}

/// `GET /v1/connections`, and the answer to a connect.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Connections {
    #[serde(default, deserialize_with = "objects")]
    pub connections: Vec<Connection>,
}

/// One connected account. The secret never comes back.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    #[serde(default, deserialize_with = "lenient")]
    pub connector: Option<String>,
    /// `user` or `org`.
    #[serde(default, deserialize_with = "lenient")]
    pub scope: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub account: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub identity: Option<String>,
    /// `active` or `needs_reconnect`.
    #[serde(default, deserialize_with = "lenient")]
    pub status: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub suspended: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    pub last4: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub created_at: Option<String>,
}

/// `GET /v1/connections/github/repositories`: the repositories the person's own `github` connection reaches.
/// `next_cursor` names the next page, None at the last one.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubRepositories {
    #[serde(default, deserialize_with = "objects")]
    pub repositories: Vec<GithubRepository>,
    #[serde(default, deserialize_with = "lenient")]
    pub next_cursor: Option<String>,
}

/// One repository of [`GithubRepositories`].
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubRepository {
    /// `owner/name`.
    #[serde(default, deserialize_with = "lenient")]
    pub full_name: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub url: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub private: Option<bool>,
    /// RFC 3339, None for a repository nobody pushed to.
    #[serde(default, deserialize_with = "lenient")]
    pub pushed_at: Option<String>,
}

/// `DELETE /v1/connections/{connector}/{account}`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Disconnected {
    #[serde(default, deserialize_with = "optional_object")]
    pub disconnected: Option<Connection>,
}

/// `GET /v1/policies/connectors`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Availabilities {
    #[serde(default, deserialize_with = "objects")]
    pub connectors: Vec<Availability>,
}

/// Who may use one connector: an item of [`Availabilities`], and the answer to a `PUT`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Availability {
    #[serde(default, deserialize_with = "lenient")]
    pub name: Option<String>,
    /// `disabled`, `available` or `enabled_for_all`.
    #[serde(default, deserialize_with = "lenient")]
    pub availability: Option<String>,
    /// Team slugs. Empty means the whole organization.
    #[serde(default, deserialize_with = "strings")]
    pub teams: Vec<String>,
    /// Nobody chose yet.
    #[serde(default, deserialize_with = "lenient")]
    pub default: Option<bool>,
}

/// `GET` and `PUT /v1/policies/chat-writes`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ChatWrites {
    #[serde(default, deserialize_with = "lenient")]
    pub enabled: Option<bool>,
}

// ------------------------------------------------------------------ Connector-only reads

/// A form's `properties`, in order. A property that is not an object reads as an input with nothing set.
fn properties<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<(String, FormField)>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Object(fields) => fields
            .iter()
            .map(|(name, field)| (name.clone(), object(field).unwrap_or_default()))
            .collect(),
        _ => Vec::new(),
    })
}

fn member_access<'de, D: Deserializer<'de>>(deserializer: D) -> Result<MemberAccess, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Bool(true) => MemberAccess::Usable,
        Value::Bool(false) => MemberAccess::Unavailable,
        _ => MemberAccess::Unknown,
    })
}

#[cfg(test)]
#[path = "connectors_tests.rs"]
mod tests;
