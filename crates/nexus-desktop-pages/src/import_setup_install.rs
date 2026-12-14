//! "Add from a link": a catalog item opened from an install link (`nexus://install/<handle>/<item>`), shown on top of
//! Bring your setup. The shell sets [`PendingInstall`] and opens the page; the page takes the link, reads the item
//! (`GET /v1/catalog/<handle>/<item>`) and, when the person presses Add to Nexus, records the install
//! (`POST …/install`) and saves the pinned manifest the way an import saves its plan.
//!
//! Desktop adds setups (skills, MCP servers, rules). Themes and bots open on the web, which installs them.

use gpui_kit::*;
use nexus_desktop_core::install_link::{self, InstallLink};
use nexus_importers::catalog::{self, Contents};
use nexus_importers::plan::Existing;
use serde_json::{Value, json};

use super::import_setup::{ImportSetupPage, Outcome};
use super::{Load, Verb, fetch};

/// The install link the shell opened last, waiting for Bring your setup to take it.
#[derive(Default)]
pub struct PendingInstall(pub Option<String>);

impl Global for PendingInstall {}

/// Keep `url` for the page, which takes it when it opens or, already open, at once.
pub fn hand_over(url: &str, cx: &mut App) {
    cx.set_global(PendingInstall(Some(url.to_string())));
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

    /// Desktop adds setups only.
    pub(crate) fn installs_here(&self) -> bool {
        self.kind == "setup"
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
}

impl Install {
    /// What adding it would do now, against what Nexus has.
    pub(crate) fn contents(&self, existing: &Existing) -> Option<Contents> {
        match (&self.link, &self.item) {
            (Ok(link), Load::Ready(item)) if item.installs_here() => {
                Some(catalog::setup(&item.manifest, &link.name(), existing))
            }
            _ => None,
        }
    }
}

impl ImportSetupPage {
    /// Take the link the shell left, if any, and read its item.
    pub(crate) fn take_install(&mut self, cx: &mut Context<Self>) {
        let Some(url) = cx.try_global::<PendingInstall>().and_then(|p| p.0.clone()) else {
            return;
        };
        cx.set_global(PendingInstall(None));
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
        let existing = existing.clone();
        let link = link.clone();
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
                Ok(value) => {
                    let manifest = value.get("manifest").cloned().unwrap_or(Value::Null);
                    let plan = catalog::setup(&manifest, &link.name(), &existing).plan;
                    Ok(super::import_setup::save(plan, &gateway, &executor).await)
                }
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
