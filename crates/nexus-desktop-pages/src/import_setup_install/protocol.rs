//! One install attempt starts with a fresh preview and ends with a verified receipt.
use crate::gateway::account::AccountGateway;
use crate::{Verb, backend::DetailedRequest};
use nexus_client::profile::{catalog_install, catalog_item};
use nexus_desktop_core::install_link::InstallLink;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Setup,
    Mcp,
    Theme,
    Bot,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Approval {
    None,
    Bot,
    Permissions,
    Review,
}

#[derive(Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    handle: String,
    slug: String,
    pub kind: Kind,
    pub title: String,
    pub trust: String,
    pub version: i64,
    content_hash: String,
    approval: Approval,
    pub manifest: Value,
}

impl Snapshot {
    fn parse(value: &Value, link: &InstallLink) -> Option<Self> {
        let item: Self = serde_json::from_value(value.clone()).ok()?;
        let approval = match item.kind {
            Kind::Theme => Approval::None,
            Kind::Bot => Approval::Bot,
            Kind::Mcp => Approval::Permissions,
            Kind::Setup
                if item
                    .manifest
                    .get("mcpServers")
                    .and_then(Value::as_array)
                    .is_some_and(|servers| !servers.is_empty()) =>
            {
                Approval::Permissions
            }
            Kind::Setup => Approval::Review,
        };
        (item.handle == link.handle
            && item.slug == link.item
            && !item.title.trim().is_empty()
            && !item.trust.trim().is_empty()
            && !item.content_hash.trim().is_empty()
            && item.manifest.is_object()
            && item.approval == approval)
            .then_some(item)
    }
}

#[derive(Clone)]
enum Pin {
    Revision(String),
    Legacy,
}

impl Pin {
    fn from_preview(value: &Value) -> Option<Self> {
        let revision = value.get("revision")?.as_str()?;
        let digest = revision.strip_prefix("r1:")?;
        (digest.len() == 64 && digest.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
            .then(|| Self::Revision(revision.to_owned()))
    }
}

#[derive(Clone)]
pub(crate) struct Item {
    pub snapshot: Snapshot,
    pub by: String,
    pub summary: String,
    pin: Pin,
}

impl Item {
    pub(super) fn legacy(value: Value, link: &InstallLink) -> Option<Self> {
        Self::parse(value, link, Pin::Legacy)
    }

    fn parse(value: Value, link: &InstallLink, pin: Pin) -> Option<Self> {
        let snapshot = Snapshot::parse(&value, link)?;
        let (by, summary) = match &pin {
            Pin::Revision(_) => (snapshot.handle.clone(), String::new()),
            Pin::Legacy => {
                let by = value
                    .pointer("/owner/name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or(&snapshot.handle)
                    .to_owned();
                let summary = value
                    .get("summary")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                (by, summary)
            }
        };
        Some(Self {
            snapshot,
            by,
            summary,
            pin,
        })
    }

    pub(crate) fn installs_here(&self) -> bool {
        matches!(self.snapshot.kind, Kind::Setup | Kind::Mcp)
    }

    pub(crate) fn is_mcp(&self) -> bool {
        self.snapshot.kind == Kind::Mcp
    }

    pub(super) fn matches(&self, link: &InstallLink, receipt: &Value) -> bool {
        if !receipt.get("first").is_some_and(Value::is_boolean) {
            return false;
        }
        let Some(saved) = Snapshot::parse(receipt, link) else {
            return false;
        };
        saved == self.snapshot
            && match &self.pin {
                Pin::Revision(revision) => receipt.get("revision").and_then(Value::as_str) == Some(revision.as_str()),
                Pin::Legacy => true,
            }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Preview {
    Open,
    Renew,
}

#[derive(Serialize)]
struct Body<'a> {
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    referrer: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<&'a str>,
}

pub(super) trait Catalog {
    fn get(&self, path: String) -> DetailedRequest;
    fn post(&self, path: String, body: Value, key: String) -> DetailedRequest;
}

impl Catalog for AccountGateway {
    fn get(&self, path: String) -> DetailedRequest {
        self.request_typed(Verb::Get, path, None)
    }

    fn post(&self, path: String, body: Value, key: String) -> DetailedRequest {
        self.write_keyed(Verb::Post, path, Some(body), key)
    }
}

const INVALID: &str = "Nexus could not verify the install preview. Open the link again.";

pub(super) async fn preview(gateway: &impl Catalog, link: &InstallLink, mode: Preview) -> Result<Item, String> {
    match gateway.get(catalog_install(&link.handle, &link.item)).await {
        Ok(value) => {
            let pin = Pin::from_preview(&value).ok_or(INVALID)?;
            Item::parse(value, link, pin).ok_or_else(|| INVALID.into())
        }
        Err(nexus_client::Error::Core(error))
            if mode == Preview::Open && error.status == 405 && error.code.as_deref() == Some("method_not_allowed") =>
        {
            let value = gateway
                .get(catalog_item(&link.handle, &link.item))
                .await
                .map_err(|error| problem(&error))?;
            Item::legacy(value, link).ok_or_else(|| INVALID.into())
        }
        Err(error) => Err(problem(&error)),
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Refusal {
    Renew,
    Stop(String),
}

/// Release the selected local changes only after Gateway confirms what the person reviewed.
pub(super) async fn confirm<T>(
    gateway: &impl Catalog,
    link: &InstallLink,
    item: &Item,
    selection: T,
) -> Result<T, Refusal> {
    let body = Body {
        referrer: link.referrer.as_deref(),
        revision: match &item.pin {
            Pin::Revision(revision) => Some(revision),
            Pin::Legacy => None,
        },
    };
    let body = serde_json::to_value(body).map_err(|_| Refusal::Stop(INVALID.into()))?;
    let path = catalog_install(&link.handle, &link.item);
    match gateway.post(path, body, Uuid::new_v4().to_string()).await {
        Ok(answer) if item.matches(link, &answer) => Ok(selection),
        Ok(_) => Err(Refusal::Stop(
            "The install receipt did not match your review. Open the link again.".into(),
        )),
        Err(nexus_client::Error::Core(error))
            if matches!(
                (error.status, error.code.as_deref()),
                (409, Some("catalog_revision_stale")) | (428, Some("catalog_revision_required"))
            ) =>
        {
            Err(Refusal::Renew)
        }
        Err(error) => Err(Refusal::Stop(problem(&error))),
    }
}

fn problem(error: &nexus_client::Error) -> String {
    match error {
        nexus_client::Error::Core(core) if core.code.as_deref() == Some("person_required") => {
            "Sign in with your own account to add items.".into()
        }
        nexus_client::Error::Core(core) if core.status == 403 => "You cannot install this item.".into(),
        nexus_client::Error::Core(core) if core.status == 404 => {
            "Nexus has no item at this link. It may be private or removed.".into()
        }
        _ => "Nexus could not confirm this install. Open the link again to review it.".into(),
    }
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
