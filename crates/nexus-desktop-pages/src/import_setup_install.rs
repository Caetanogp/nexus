//! Review an install link before recording consent or applying its manifest locally.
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
use uuid::Uuid;

mod protocol;
pub(crate) use protocol::{Item, Kind};
use protocol::{Preview, Refusal};

use super::Load;
use super::import_setup::{ImportSetupPage, Outcome, filter_servers, server_exclusion};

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

impl PendingInstall {
    fn take(current: bool, busy: bool, cx: &mut App) -> Option<(String, bool)> {
        if !cx.try_global::<Self>()?.ready(current, busy) {
            return None;
        }
        let pending = cx.global_mut::<Self>();
        Some((pending.url.take()?, pending.from_browse))
    }

    fn ready(&self, current: bool, busy: bool) -> bool {
        current && !busy && self.url.is_some()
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
    mode: Preview,
    pub previous: Option<String>,
    pub review_id: Uuid,
    pub link: Result<InstallLink, String>,
    pub item: Load<Item>,
    pub adding: Adding,
    /// An MCP item's value fields, one per variable or header it names, made when the page first draws the item.
    pub values: Vec<(String, Entity<InputState>)>,
    /// Opened from Settings › Browse.
    pub from_browse: bool,
}

impl Install {
    fn loading(link: Result<InstallLink, String>, mode: Preview) -> Self {
        Self {
            mode,
            from_browse: false,
            previous: None,
            review_id: Uuid::new_v4(),
            link,
            item: Load::Loading,
            adding: match mode {
                Preview::Open => Adding::Idle,
                Preview::Renew => {
                    Adding::Failed("Review the updated item and enter any values again before adding it.".into())
                }
            },
            values: Vec::new(),
        }
    }

    fn queued(url: &str, link: &InstallLink, result: &Result<Outcome, Refusal>) -> Self {
        let mut next = Self::loading(install_link::read(url), Preview::Open);
        // Only carry the validated item name and result. Errors can contain private data.
        let name = link.name();
        next.previous = Some(match result {
            Ok(outcome) if outcome.skipped.is_empty() && outcome.problems.is_empty() => format!("Added {name}."),
            Ok(outcome) if outcome.instructions || !outcome.skills.is_empty() || !outcome.servers.is_empty() => {
                format!("Added part of {name}. Some entries failed or were skipped.")
            }
            Ok(_) => format!("Could not add {name}. Check your setup before trying again."),
            Err(Refusal::Stop(_)) => format!("Could not verify {name}. Nothing was saved locally."),
            Err(Refusal::Renew) => format!("Review {name} again. Reopen its link to continue."),
        });
        next
    }

    fn apply_preview(&mut self, result: Result<Item, String>) {
        self.item = match result {
            Ok(item) => Load::Ready(item),
            Err(error) => Load::Failed(error.into()),
        };
    }

    fn may_confirm(&self, review_id: Uuid) -> bool {
        self.review_id == review_id
            && matches!(&self.item, Load::Ready(item) if item.installs_here())
            && matches!(self.adding, Adding::Idle | Adding::Failed(_))
    }

    /// What adding it would do now, against what Nexus has.
    pub(crate) fn contents(&self, existing: &Existing) -> Option<Contents> {
        match (&self.link, &self.item) {
            (Ok(link), Load::Ready(item)) if item.snapshot.kind == Kind::Setup => {
                let mut contents = catalog::setup(&item.snapshot.manifest, &link.name(), existing);
                for row in &mut contents.rows {
                    if row.kind == catalog::Kind::Mcp
                        && let Some(reason) = server_exclusion(&row.name)
                    {
                        row.adds = false;
                        row.note = Some(reason);
                    }
                }
                filter_servers(&mut contents.plan, |_| catalog::Kind::Mcp.label().into());
                Some(contents)
            }
            _ => None,
        }
    }

    /// An MCP item's server, against the servers Nexus has.
    pub(crate) fn mcp(&self, existing: &Existing) -> Option<McpOffer> {
        match &self.item {
            Load::Ready(item) if item.is_mcp() => {
                let mut offer = catalog::mcp_item(&item.snapshot.manifest, existing)?;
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

enum Completion {
    Ignore,
    Finished,
    Preview(Install),
}

fn complete(
    review: &mut Option<Install>,
    current: bool,
    id: Uuid,
    result: Result<Outcome, Refusal>,
    pending: impl FnOnce() -> Option<(String, bool)>,
) -> Completion {
    retain_review(review, current);
    let Some(install) = review.as_mut().filter(|install| install.review_id == id) else {
        return Completion::Ignore;
    };
    let Ok(link) = &install.link else {
        return Completion::Ignore;
    };
    install.values.clear();
    if let Some((url, from_browse)) = pending() {
        let mut next = Install::queued(&url, link, &result);
        next.from_browse = from_browse;
        return Completion::Preview(next);
    }
    match result {
        Ok(outcome) => install.adding = Adding::Done(outcome),
        Err(Refusal::Renew) => {
            let mut next = Install::loading(Ok(link.clone()), Preview::Renew);
            next.previous = install.previous.take();
            next.from_browse = install.from_browse;
            return Completion::Preview(next);
        }
        Err(Refusal::Stop(why)) => {
            install.item = Load::Failed(why.into());
            install.adding = Adding::Idle;
        }
    }
    Completion::Finished
}

fn retain_review(install: &mut Option<Install>, current: bool) -> bool {
    if !current {
        *install = None;
    }
    current
}

impl ImportSetupPage {
    pub(super) fn retain_current_review(&mut self) -> bool {
        let current = self.current();
        retain_review(&mut self.install, current)
    }

    /// Take the link the shell left, if any, and read its item.
    pub(crate) fn take_install(&mut self, cx: &mut Context<Self>) {
        let current = self.retain_current_review();
        if !current {
            cx.notify();
        }
        if let Some((url, from_browse)) = PendingInstall::take(current, self.busy, cx) {
            let mut install = Install::loading(install_link::read(&url), Preview::Open);
            install.from_browse = from_browse;
            self.start_preview(install, cx);
        }
    }

    fn start_preview(&mut self, install: Install, cx: &mut Context<Self>) {
        let mode = install.mode;
        let link = install.link.clone();
        let review_id = install.review_id;
        self.install = Some(install);
        cx.notify();
        let Ok(link) = link else { return };
        let gateway = self.ctx.gateway.clone();
        cx.spawn(async move |this, cx| {
            let result = protocol::preview(&gateway, &link, mode).await;
            this.update(cx, |this, cx| {
                if !this.retain_current_review() {
                    return;
                }
                let Some(install) = this.install.as_mut().filter(|install| install.review_id == review_id) else {
                    return;
                };
                install.apply_preview(result);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// An MCP item's value fields, once the item is read: empty and masked, one per name.
    pub(crate) fn make_value_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(install) = self.install.as_mut() else { return };
        if !install.values.is_empty() || matches!(install.adding, Adding::Busy | Adding::Done(_)) {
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
    pub(crate) fn add_install(&mut self, review_id: Uuid, cx: &mut Context<Self>) {
        if !self.current() || self.busy {
            return;
        }
        let Some(install) = self.install.as_mut() else { return };
        let (Ok(link), Load::Ready(item)) = (&install.link, &install.item) else {
            return;
        };
        if !install.may_confirm(review_id) {
            return;
        }
        let Load::Ready(existing) = &self.existing else { return };
        let link = link.clone();
        let reviewed = item.clone();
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
        let gateway = self.ctx.gateway.clone();
        let executor = cx.background_executor().clone();
        let saved = self.ctx.settings_saved.clone();
        cx.spawn(async move |this, cx| {
            let result = match protocol::confirm(&gateway, &link, &reviewed, selection).await {
                Ok(_) if !gateway.current() => Err(Refusal::Stop("The signed-in account changed.".into())),
                Ok(Selection::Server(offer, values)) => Ok(add_server(&offer, values, gateway, &executor).await),
                Ok(Selection::Setup(plan)) => Ok(super::import_setup::save(plan, &gateway, &executor).await),
                Err(refusal) => Err(refusal),
            };
            this.update(cx, |this, cx| {
                this.busy = false;
                let current = this.current();
                let refresh = result.is_ok();
                let servers_saved = result.as_ref().is_ok_and(|outcome| !outcome.servers.is_empty());
                let completion = complete(&mut this.install, current, review_id, result, || {
                    PendingInstall::take(current, this.busy, cx)
                });
                match completion {
                    Completion::Ignore => return,
                    Completion::Preview(next) => this.start_preview(next, cx),
                    Completion::Finished => {}
                }
                if servers_saved {
                    saved(&crate::desktop_settings::load(), cx);
                }
                if refresh {
                    this.refresh(cx);
                }
                cx.notify();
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

/// Save an MCP item's server under its free name, with the values typed for it.
async fn add_server(
    offer: &McpOffer,
    values: nexus_desktop_services::mcp::Values,
    gateway: crate::gateway::account::AccountGateway,
    executor: &BackgroundExecutor,
) -> Outcome {
    let server = super::import_setup::server(offer.to_add());
    let name = server.name.clone();
    let written = executor
        .spawn(super::import_setup::commit_servers(gateway, move || {
            crate::mcp::add_one(server, values)
        }))
        .await;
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

#[cfg(test)]
#[path = "import_setup_install_tests.rs"]
mod tests;
