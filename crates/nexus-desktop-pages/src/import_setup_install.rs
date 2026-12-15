//! "Add from a link": a catalog item opened from an install link (`nexus://install/<handle>/<item>`), shown on top of
//! Bring your setup. The shell sets [`PendingInstall`] and opens the page; the page takes the link, reads the item
//! (`GET /v1/catalog/<handle>/<item>`) and, when the person presses Add to Nexus, records the install
//! (`POST …/install`) and saves the pinned manifest the way an import saves its plan.
//!
//! Desktop adds setups (skills, MCP servers, rules) and MCP server items. An MCP item shows what it runs and an empty
//! field for each value it needs (never filled in for the person); a name Nexus already has is refused, with an
//! "Add as <name>-2" choice instead. Themes and bots open on the web, which installs them.

use gpui_kit::component::input::InputState;
use gpui_kit::*;
use nexus_desktop_core::install_link::{self, InstallLink};
use nexus_importers::catalog::{self, Contents, McpOffer};
use nexus_importers::plan::Existing;
use nexus_workbench::mcp_servers::CustomName;
use serde_json::{Value, json};

use super::import_setup::{ImportSetupPage, Outcome};
use super::{Load, Verb, fetch};

/// The install link the shell or Browse opened last, waiting for Bring your setup to take it.
#[derive(Default)]
pub struct PendingInstall {
    pub url: Option<String>,
    /// Browse opened it, not a link from outside the app: the section says so and offers the way back.
    pub from_browse: bool,
}

impl Global for PendingInstall {}

/// Keep `url` for the page, which takes it when it opens or, already open, at once.
pub fn hand_over(url: &str, cx: &mut App) {
    cx.set_global(PendingInstall {
        url: Some(url.to_string()),
        from_browse: false,
    });
}

/// [`hand_over`] for an item opened in Settings › Browse.
pub(crate) fn hand_over_from_browse(url: &str, cx: &mut App) {
    cx.set_global(PendingInstall {
        url: Some(url.to_string()),
        from_browse: true,
    });
}

/// What the item's page on the web says about it, from `GET /v1/catalog/<handle>/<item>`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Item {
    pub kind: String,
    pub title: String,
    pub summary: String,
    /// The publisher's name, else their handle.
    pub by: String,
    pub trust: String,
    pub version: i64,
    pub manifest: Value,
}

impl Item {
    pub(crate) fn of(value: &Value) -> Option<Item> {
        let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let owner = value.get("owner");
        let by = owner
            .and_then(|o| o.get("name"))
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .or_else(|| owner.and_then(|o| o.get("handle")).and_then(Value::as_str))
            .unwrap_or_default()
            .to_string();
        let title = text("title");
        (!title.is_empty()).then(|| Item {
            kind: text("kind"),
            title,
            summary: text("summary"),
            by,
            trust: text("trust"),
            version: value.get("version").and_then(Value::as_i64).unwrap_or(1),
            manifest: value.get("manifest").cloned().unwrap_or(Value::Null),
        })
    }

    /// Desktop adds setups and MCP servers.
    pub(crate) fn installs_here(&self) -> bool {
        self.kind == "setup" || self.is_mcp()
    }

    pub(crate) fn is_mcp(&self) -> bool {
        self.kind == "mcp"
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Adding {
    Idle,
    Busy,
    Done(Outcome),
    Failed(String),
}

/// The install section's state.
pub(crate) struct Install {
    pub link: Result<InstallLink, String>,
    pub item: Load<Item>,
    pub adding: Adding,
    /// An MCP item's value fields, one per variable or header it names, made when the page first draws the item.
    pub values: Vec<(String, Entity<InputState>)>,
    /// Opened from Settings › Browse.
    pub from_browse: bool,
}

impl Install {
    /// What adding it would do now, against what Nexus has.
    pub(crate) fn contents(&self, existing: &Existing) -> Option<Contents> {
        match (&self.link, &self.item) {
            (Ok(link), Load::Ready(item)) if item.kind == "setup" => {
                let mut contents = catalog::setup(&item.manifest, &link.name(), existing);
                for row in &mut contents.rows {
                    if row.kind == catalog::Kind::Mcp
                        && let Err(reason) = CustomName::parse(&row.name)
                    {
                        row.adds = false;
                        row.note = Some(reason);
                    }
                }
                contents
                    .plan
                    .mcp_servers
                    .retain(|draft| CustomName::parse(&draft.name).is_ok());
                Some(contents)
            }
            _ => None,
        }
    }

    /// An MCP item's server, against the servers Nexus has.
    pub(crate) fn mcp(&self, existing: &Existing) -> Option<McpOffer> {
        match &self.item {
            Load::Ready(item) if item.is_mcp() => {
                let mut offer = catalog::mcp_item(&item.manifest, existing)?;
                if CustomName::parse(offer.name()).is_err() {
                    // A suffix cannot escape a reserved double delimiter. Use a separate stem.
                    let taken: std::collections::BTreeSet<_> =
                        existing.mcp_servers.iter().map(|n| n.to_ascii_lowercase()).collect();
                    let name = (1..=taken.len() + 1)
                        .map(|n| format!("custom-mcp-{n}"))
                        .find(|name| !taken.contains(name) && CustomName::parse(name).is_ok())?;
                    offer.add_as = Some(name);
                }
                Some(offer)
            }
            _ => None,
        }
    }

    /// The values typed for the server added as `name`, nothing for an empty field.
    pub(crate) fn typed(&self, name: &str, cx: &App) -> nexus_desktop_services::mcp::Values {
        let typed: std::collections::BTreeMap<String, String> = self
            .values
            .iter()
            .map(|(secret, input)| (secret.clone(), input.read(cx).value().to_string()))
            .filter(|(_, value)| !value.is_empty())
            .collect();
        if typed.is_empty() {
            Default::default()
        } else {
            [(name.to_string(), typed)].into()
        }
    }
}

impl ImportSetupPage {
    /// Take the link the shell left, if any, and read its item.
    pub(crate) fn take_install(&mut self, cx: &mut Context<Self>) {
        let Some((url, from_browse)) = cx
            .try_global::<PendingInstall>()
            .and_then(|p| p.url.clone().map(|url| (url, p.from_browse)))
        else {
            return;
        };
        cx.set_global(PendingInstall::default());
        if self.install.as_ref().is_some_and(|i| i.adding == Adding::Busy) {
            return;
        }
        let link = install_link::read(&url);
        let item = if link.is_ok() {
            Load::Loading
        } else {
            Load::Failed("".into())
        };
        self.install = Some(Install {
            link: link.clone(),
            item,
            adding: Adding::Idle,
            values: Vec::new(),
            from_browse,
        });
        if let Ok(link) = link {
            let request = self.ctx.gateway.request_typed(
                Verb::Get,
                nexus_client::profile::catalog_item(&link.handle, &link.item),
                None,
            );
            fetch(cx, request, move |this: &mut Self, result, cx| {
                let Some(install) = this.install.as_mut().filter(|i| i.link.as_ref() == Ok(&link)) else {
                    return;
                };
                install.item = match result {
                    Ok(value) => match Item::of(&value) {
                        Some(item) => Load::Ready(item),
                        None => Load::Failed("Nexus answered with no item.".into()),
                    },
                    Err(error) => Load::Failed(read_problem(&error).into()),
                };
                cx.notify();
            });
        }
        cx.notify();
    }

    /// An MCP item's value fields, once the item is read: empty and masked, one per name.
    pub(crate) fn make_value_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(install) = self.install.as_mut() else { return };
        if !install.values.is_empty() {
            return;
        }
        let Some(offer) = install.mcp(&Existing::default()) else {
            return;
        };
        install.values = offer
            .draft
            .secrets
            .iter()
            .map(|secret| {
                let input = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Value"));
                (secret.clone(), input)
            })
            .collect();
    }

    /// Add to Nexus: record the install, then save its pinned manifest.
    pub(crate) fn add_install(&mut self, cx: &mut Context<Self>) {
        if !self.current() || self.busy {
            return;
        }
        let Some(install) = self.install.as_mut() else { return };
        let (Ok(link), Load::Ready(item)) = (&install.link, &install.item) else {
            return;
        };
        if !item.installs_here() || matches!(install.adding, Adding::Busy | Adding::Done(_)) {
            return;
        }
        let Load::Ready(existing) = &self.existing else { return };
        let link = link.clone();
        let reviewed = item.manifest.clone();
        let selection = if item.is_mcp() {
            let Some(offer) = install.mcp(existing) else { return };
            let values = install.typed(offer.name(), cx);
            Selection::Server(offer, values)
        } else {
            let Some(contents) = install.contents(existing) else {
                return;
            };
            if contents.plan.is_empty() {
                return;
            }
            Selection::Setup(contents.plan)
        };
        install.adding = Adding::Busy;
        self.busy = true;
        let body = match &link.referrer {
            Some(handle) => json!({ "ref": handle }),
            None => json!({}),
        };
        let gateway = self.ctx.gateway.clone();
        let executor = cx.background_executor().clone();
        let saved = self.ctx.settings_saved.clone();
        cx.spawn(async move |this, cx| {
            let answer = gateway
                .request_typed(
                    Verb::Post,
                    nexus_client::profile::catalog_install(&link.handle, &link.item),
                    Some(body),
                )
                .await;
            let result = match answer {
                Ok(value) if !matches_review(&reviewed, &value) => {
                    Err("The item changed. Open the link again to review it.".into())
                }
                Ok(_) => match selection {
                    Selection::Server(offer, values) => Ok(add_server(&offer, values, &executor).await),
                    Selection::Setup(plan) => Ok(super::import_setup::save(plan, &gateway, &executor).await),
                },
                Err(error) => Err(install_problem(&error)),
            };
            this.update(cx, |this, cx| {
                this.busy = false;
                if let Ok(outcome) = &result
                    && !outcome.servers.is_empty()
                {
                    saved(&crate::desktop_settings::load(), cx);
                }
                if let Some(install) = this.install.as_mut() {
                    install.adding = match result {
                        Ok(outcome) => Adding::Done(outcome),
                        Err(why) => Adding::Failed(why),
                    };
                }
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

enum Selection {
    Server(McpOffer, nexus_desktop_services::mcp::Values),
    Setup(nexus_importers::Plan),
}

fn matches_review(reviewed: &Value, answer: &Value) -> bool {
    answer.get("manifest") == Some(reviewed)
}

/// Save an MCP item's server under its free name, with the values typed for it.
async fn add_server(
    offer: &McpOffer,
    values: nexus_desktop_services::mcp::Values,
    executor: &BackgroundExecutor,
) -> Outcome {
    let server = super::import_setup::server(offer.to_add());
    let name = server.name.clone();
    let written = executor.spawn(async move { crate::mcp::add_one(server, values) }).await;
    match written {
        Ok(()) => Outcome {
            servers: vec![name],
            ..Outcome::default()
        },
        Err(error) => Outcome {
            problems: vec![format!("MCP server {name}: {error}")],
            ..Outcome::default()
        },
    }
}

fn read_problem(error: &nexus_client::Error) -> String {
    match error {
        nexus_client::Error::Core(core) if core.status == 404 => {
            "Nexus has no item at this link. It may be private or removed.".into()
        }
        nexus_client::Error::Core(core) => core.message.clone(),
        other => other.to_string(),
    }
}

fn install_problem(error: &nexus_client::Error) -> String {
    match error {
        nexus_client::Error::Core(core) => match core.code.as_deref() {
            Some("person_required") => "Sign in with your own account to add items.".into(),
            _ if core.status == 404 => "Nexus has no item at this link any more.".into(),
            _ => core.message.clone(),
        },
        other => other.to_string(),
    }
}

#[cfg(test)]
#[path = "import_setup_install_tests.rs"]
mod tests;
