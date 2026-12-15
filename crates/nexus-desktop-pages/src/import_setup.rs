//! Settings › Skills › Bring your setup: Claude Code, Cursor and Codex setups found on this computer, imported into
//! Nexus in one press. `nexus-importers` finds them and plans the import; this page loads what Nexus has, saves the
//! plan and offers to publish each imported skill on the person's profile.
//!
//! - Skills: `POST /v1/skills`, one per skill.
//! - Instructions: the picked files appended to the person's instructions (`PUT /v1/agent-instructions`).
//! - MCP servers: appended to Settings (`mcp::save_list`), with no values.
//! - Publish: `POST /v1/profile/items`, a setup of one skill. The button shows only when `GET /v1/profile/items`
//!   answered, so a Gateway without the catalog shows none.
//! - Add from a link: a catalog item opened from `nexus://install/…`, saved the same way (`import_setup_install.rs`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use gpui_kit::*;
use nexus_importers::plan::Existing;
use nexus_importers::{Found, McpDraft, Places, Plan, SkillDraft};
use serde_json::{Value, json};

use super::{Ctx, Load, Verb, fetch, ui};

pub const NATIVE: bool = true;

pub fn build(ctx: Ctx, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    Some(cx.new(|cx| ImportSetupPage::new(ctx, window, cx)).into())
}

pub(super) fn build_locked(cx: &mut App) -> AnyView {
    ui::locked_page(cx, |palette| {
        gpui_kit::component::v_flex()
            .gap(px(12.))
            .child(ui::lead(LEAD, palette))
            .child(ui::disabled_button("import-setup-run", "Import", palette))
            .into_any_element()
    })
}

pub(crate) const LEAD: &str = "Bring your Claude Code, Cursor and Codex setup into Nexus: skills, instructions and \
     MCP servers. Nothing leaves this computer until you press Import. Keys and tokens never do: a server's values \
     stay blank for you to fill in.";

/// A skill saved by this import, for its row's Publish button.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Imported {
    pub name: String,
    pub description: String,
    pub id: String,
    pub version: u64,
}

/// What one press of Import did.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Outcome {
    pub skills: Vec<Imported>,
    pub instructions: bool,
    pub servers: Vec<String>,
    /// The servers as saved, for "Publish as a setup".
    pub server_drafts: Vec<McpDraft>,
    /// Keep plan exclusions separate from errors returned while saving.
    pub skipped: Vec<(String, String)>,
    pub problems: Vec<String>,
}

/// Whether this account can publish: unknown until `GET /v1/profile/items` answers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Publishing {
    Unknown,
    Available,
    Hidden,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Published {
    Busy,
    /// The item's public link, when its owner has a handle.
    Done(Option<String>),
    Failed(String),
}

pub(crate) struct ImportSetupPage {
    pub(crate) ctx: Ctx,
    marker: Option<String>,
    pub(crate) project: Option<PathBuf>,
    pub(crate) found: Load<Vec<Found>>,
    pub(crate) existing: Load<Existing>,
    pub(crate) picked: BTreeSet<String>,
    pub(crate) busy: bool,
    pub(crate) problem: Option<String>,
    pub(crate) outcome: Option<Outcome>,
    pub(crate) publishing: Publishing,
    pub(crate) published: BTreeMap<String, Published>,
    /// "Publish as a setup": everything this import saved, as one item.
    pub(crate) bundle: Option<Published>,
    /// An item opened from an install link (`import_setup_install.rs`).
    pub(crate) install: Option<super::import_setup_install::Install>,
    _pending: Subscription,
    /// Bumped on each scan, so an older scan's answer is dropped.
    epoch: u64,
}

pub(super) fn same_account(owner: Option<&str>, active: Option<&str>) -> bool {
    owner.is_some() && owner == active
}

impl ImportSetupPage {
    fn new(ctx: Ctx, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let marker = ctx.gateway.marker();
        // A link opened while the page is open shows at once.
        let pending = cx
            .observe_global::<super::import_setup_install::PendingInstall>(|this: &mut Self, cx| this.take_install(cx));
        let mut page = Self {
            ctx,
            marker,
            project: None,
            found: Load::Loading,
            existing: Load::Loading,
            picked: BTreeSet::new(),
            busy: false,
            problem: None,
            outcome: None,
            publishing: Publishing::Unknown,
            published: BTreeMap::new(),
            bundle: None,
            install: None,
            _pending: pending,
            epoch: 0,
        };
        page.refresh(cx);
        page.probe_publishing(cx);
        page.take_install(cx);
        page
    }

    pub(crate) fn current(&self) -> bool {
        same_account(self.marker.as_deref(), self.ctx.gateway.marker().as_deref())
    }

    /// Scan this computer and read what Nexus has, then pick the rows that add something.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.current() || self.busy {
            return;
        }
        self.epoch += 1;
        let epoch = self.epoch;
        self.found = Load::Loading;
        self.existing = Load::Loading;
        let places = Places {
            home: dirs::home_dir().unwrap_or_default(),
            project: self.project.clone(),
        };
        let scan = cx
            .background_executor()
            .spawn(async move { nexus_importers::scan(&places) });
        let gateway = self.ctx.gateway.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let mut found = scan.await;
            for row in &mut found {
                if let Some(reason) = exclusion(row) {
                    row.notes.push(reason);
                }
            }
            let existing = read_existing(&gateway, &executor).await;
            this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                this.picked = match &existing {
                    Ok(existing) => default_picks(&found, existing),
                    Err(_) => BTreeSet::new(),
                };
                this.found = Load::Ready(found);
                this.existing = match existing {
                    Ok(existing) => Load::Ready(existing),
                    Err(error) => Load::Failed(error.into()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn probe_publishing(&mut self, cx: &mut Context<Self>) {
        let request = self
            .ctx
            .gateway
            .request_typed(Verb::Get, nexus_client::profile::ITEMS.into(), None);
        fetch(cx, request, |this, result, cx| {
            this.publishing = if result.is_ok() {
                Publishing::Available
            } else {
                Publishing::Hidden
            };
            cx.notify();
        });
    }

    /// "Choose folder…": also look in a project folder.
    pub(crate) fn choose_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Look in this project".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(folder) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                this.project = Some(folder);
                this.outcome = None;
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if !self.picked.remove(key) {
            let Load::Ready(found) = &self.found else { return };
            if !found.iter().any(|row| row.key == key && exclusion(row).is_none()) {
                return;
            }
            self.picked.insert(key.to_string());
        }
        cx.notify();
    }

    /// The plan for what is picked now; None until both loads are ready.
    pub(crate) fn plan(&self) -> Option<Plan> {
        match (&self.found, &self.existing) {
            (Load::Ready(found), Load::Ready(existing)) => Some(selected_plan(found, &self.picked, existing)),
            _ => None,
        }
    }

    /// Save the plan: skills, then instructions, then MCP servers. Each step goes on when one before it failed.
    pub(crate) fn import(&mut self, cx: &mut Context<Self>) {
        if !self.current() || self.busy {
            return;
        }
        let Some(plan) = self.plan().filter(|plan| !plan.is_empty()) else {
            return;
        };
        self.busy = true;
        self.problem = None;
        self.outcome = None;
        self.bundle = None;
        let gateway = self.ctx.gateway.clone();
        let executor = cx.background_executor().clone();
        let saved = self.ctx.settings_saved.clone();
        cx.spawn(async move |this, cx| {
            let outcome = save(plan, &gateway, &executor).await;
            this.update(cx, |this, cx| {
                this.busy = false;
                if !this.retain_current_review() {
                    return;
                }
                if !outcome.servers.is_empty() {
                    saved(&crate::desktop_settings::load(), cx);
                }
                this.outcome = Some(outcome);
                // What Nexus has now changed: read it again, so the rows say "Already in Nexus".
                this.refresh(cx);
                this.take_install(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// "Publish to your profile" on an imported skill.
    pub(crate) fn publish(&mut self, skill: &Imported, cx: &mut Context<Self>) {
        if !self.current()
            || matches!(
                self.published.get(&skill.id),
                Some(Published::Busy | Published::Done(_))
            )
        {
            return;
        }
        self.published.insert(skill.id.clone(), Published::Busy);
        let id = skill.id.clone();
        let site = self.ctx.gateway.site_url();
        let request = self.ctx.gateway.request_typed(
            Verb::Post,
            nexus_client::profile::ITEMS.into(),
            Some(publish_body(skill)),
        );
        fetch(cx, request, move |this, result, cx| {
            let state = match result {
                Ok(value) => Published::Done(published_link(&site, &value)),
                Err(error) => Published::Failed(publish_problem(error)),
            };
            this.published.insert(id, state);
            cx.notify();
        });
        cx.notify();
    }
}

fn exclusion(row: &Found) -> Option<String> {
    let nexus_importers::Item::Mcp(draft) = &row.item else {
        return None;
    };
    server_exclusion(&draft.name)
}

pub(super) fn server_exclusion(name: &str) -> Option<String> {
    nexus_workbench::mcp_servers::CustomName::parse(name)
        .err()
        .map(|_| "This MCP server name is unavailable.".into())
}

/// Catalog entries and names allocated by the importer must both pass the settings check.
pub(super) fn filter_servers(plan: &mut Plan, label: impl Fn(&McpDraft) -> String) {
    plan.mcp_servers.retain(|draft| {
        if let Some(reason) = server_exclusion(&draft.name) {
            plan.skipped.push((label(draft), reason));
            return false;
        }
        true
    });
}

fn selected_plan(found: &[Found], picked: &BTreeSet<String>, existing: &Existing) -> Plan {
    // Filter before the importer assigns source suffixes to duplicate names.
    let mut selected = picked.clone();
    let mut skipped = Vec::new();
    for row in found {
        if let Some(reason) = exclusion(row)
            && selected.remove(&row.key)
        {
            skipped.push((row.key.clone(), reason));
        }
    }
    let mut plan = nexus_importers::plan(found, &selected, existing);
    // A source suffix can push an otherwise valid name past the harness limit.
    filter_servers(&mut plan, |draft| draft.name.clone());
    plan.skipped.extend(skipped);
    plan
}

impl ImportSetupPage {
    /// "Publish as a setup": the skills and MCP servers this import saved, as one setup on the person's profile.
    pub(crate) fn publish_setup(&mut self, cx: &mut Context<Self>) {
        if !self.current() || matches!(self.bundle, Some(Published::Busy | Published::Done(_))) {
            return;
        }
        let Some((body, _)) = self.outcome.as_ref().and_then(setup_body) else {
            return;
        };
        self.bundle = Some(Published::Busy);
        let site = self.ctx.gateway.site_url();
        let request = self
            .ctx
            .gateway
            .request_typed(Verb::Post, nexus_client::profile::ITEMS.into(), Some(body));
        fetch(cx, request, move |this, result, cx| {
            this.bundle = Some(match result {
                Ok(value) => Published::Done(published_link(&site, &value)),
                Err(error) => Published::Failed(publish_problem(error)),
            });
            cx.notify();
        });
        cx.notify();
    }
}

/// The setup "Publish as a setup" sends: every skill and MCP server the import saved, and what was left out with why.
/// Instructions stay out: a CLAUDE.md or AGENTS.md is often about one person's machine and projects. None when
/// nothing can be published.
pub(crate) fn setup_body(outcome: &Outcome) -> Option<(Value, Vec<String>)> {
    let skills: Vec<Value> = outcome
        .skills
        .iter()
        .filter(|skill| !skill.id.is_empty())
        .map(|skill| json!({ "id": skill.id, "version": skill.version }))
        .collect();
    let (servers, left) = nexus_importers::catalog::publish_servers(&outcome.server_drafts);
    if skills.is_empty() && servers.is_empty() {
        return None;
    }
    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut parts = Vec::new();
    if !skills.is_empty() {
        parts.push(count(skills.len(), "skill", "skills"));
    }
    if !servers.is_empty() {
        parts.push(count(servers.len(), "MCP server", "MCP servers"));
    }
    let summary = format!("My setup: {}.", parts.join(" and "));
    let body = json!({
        "slug": "my-setup",
        "kind": "setup",
        "title": "My setup",
        "summary": summary,
        "visibility": "public",
        "manifest": { "skills": skills, "mcpServers": servers, "rules": [] },
    });
    Some((body, left))
}

/// The rows picked when the list opens: those picked by default that add something to Nexus.
pub(crate) fn default_picks(found: &[Found], existing: &Existing) -> BTreeSet<String> {
    found
        .iter()
        .filter(|row| row.picked && exclusion(row).is_none() && existing.already(row).is_none())
        .map(|row| row.key.clone())
        .collect()
}

async fn read_existing(
    gateway: &crate::gateway::account::AccountGateway,
    executor: &BackgroundExecutor,
) -> Result<Existing, String> {
    let skills = gateway
        .request_typed(Verb::Get, nexus_client::skills::SKILLS.into(), None)
        .await
        .map_err(|error| format!("Nexus did not list your skills: {error}"))?;
    let skills = crate::skills::model::own(skills)?
        .into_iter()
        .map(|skill| skill.name)
        .collect();
    // A Gateway without instructions answers 404 or 405: the rest still imports, and instructions rows say why not.
    let (instructions, no_instructions) = match gateway
        .request_typed(Verb::Get, nexus_client::agent_instructions::MINE.into(), None)
        .await
    {
        Ok(value) => (crate::instructions::Saved::of(&value).text, false),
        Err(nexus_client::Error::Core(core)) if matches!(core.status, 404 | 405) => (String::new(), true),
        Err(error) => return Err(crate::instructions::problem(error)),
    };
    let mcp_servers = executor
        .spawn(async { crate::desktop_settings::load().mcp_servers })
        .await
        .into_iter()
        .map(|server| server.name)
        .collect();
    Ok(Existing {
        skills,
        mcp_servers,
        instructions,
        no_instructions,
    })
}

pub(crate) async fn save(
    plan: Plan,
    gateway: &crate::gateway::account::AccountGateway,
    executor: &BackgroundExecutor,
) -> Outcome {
    let mut outcome = Outcome {
        skipped: plan.skipped,
        ..Outcome::default()
    };
    for skill in plan.skills {
        let body = json!({ "content": skill.content });
        match gateway
            .request_typed(Verb::Post, nexus_client::skills::SKILLS.into(), Some(body))
            .await
        {
            Ok(value) => outcome.skills.push(imported(&skill, &value)),
            Err(error) => outcome.problems.push(format!("Skill {}: {error}", skill.name)),
        }
    }
    if let Some(text) = plan.instructions {
        match gateway
            .request_typed(
                Verb::Put,
                nexus_client::agent_instructions::MINE.into(),
                Some(json!({ "text": text })),
            )
            .await
        {
            Ok(_) => outcome.instructions = true,
            Err(error) => outcome
                .problems
                .push(format!("Instructions: {}", crate::instructions::problem(error))),
        }
    }
    if !plan.mcp_servers.is_empty() {
        let names: Vec<String> = plan.mcp_servers.iter().map(|server| server.name.clone()).collect();
        let servers = plan.mcp_servers;
        let drafts = servers.clone();
        let written = executor
            .spawn(commit_servers(gateway.clone(), move || {
                crate::mcp::save_list(servers.into_iter().map(server).collect())
            }))
            .await;
        match written {
            Ok(()) => {
                outcome.servers = names;
                outcome.server_drafts = drafts;
            }
            Err(error) => outcome.problems.push(format!("MCP servers: {error}")),
        }
    }
    outcome
}

/// Check the captured account when the worker runs, after any requests have finished.
/// Keep the guard through vault I/O and rollback. An account switch between the epoch check
/// and the credential write could otherwise save the previous account's inputs after sign-out.
pub(super) async fn commit_servers(
    gateway: crate::gateway::account::AccountGateway,
    write: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    gateway
        .dispatch(|_| write())
        .ok_or_else(|| "The signed-in account changed.".to_string())?
}

/// An imported server as Settings keeps it: on, with its secrets named and no values.
pub(crate) fn server(draft: McpDraft) -> nexus_desktop_core::settings::McpServer {
    nexus_desktop_core::settings::McpServer {
        name: draft.name,
        enabled: true,
        command: draft.command,
        args: draft.args,
        url: draft.url,
        secrets: draft.secrets,
        tool_timeout_sec: None,
        plugin: None,
    }
}

/// The saved skill from `POST /v1/skills`'s answer (`{ "id", "latestVersion", … }`, or the skill under `skill`).
pub(crate) fn imported(draft: &SkillDraft, value: &Value) -> Imported {
    let skill = value.get("skill").unwrap_or(value);
    Imported {
        name: draft.name.clone(),
        description: draft.description.clone(),
        id: skill.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
        version: skill
            .get("latestVersion")
            .or_else(|| skill.get("version"))
            .and_then(Value::as_u64)
            .unwrap_or(1),
    }
}

/// A setup of one skill, as the web's Skills page publishes it (`setupRequest`).
pub(crate) fn publish_body(skill: &Imported) -> Value {
    let summary: String = skill.description.chars().take(280).collect();
    json!({
        "slug": skill.name,
        "kind": "setup",
        "title": skill.name,
        "summary": summary,
        "visibility": "public",
        "manifest": { "skills": [{ "id": skill.id, "version": skill.version }] },
    })
}

/// `<site>/<handle>/<slug>`, or None while the person has no handle.
pub(crate) fn published_link(site: &str, value: &Value) -> Option<String> {
    let handle = value.get("handle").and_then(Value::as_str)?;
    let slug = value.get("slug").and_then(Value::as_str)?;
    Some(format!("{}/{handle}/{slug}", site.trim_end_matches('/')))
}

pub(crate) fn publish_problem(error: nexus_client::Error) -> String {
    match &error {
        nexus_client::Error::Core(core) if core.status == 409 => {
            "You already published something with this name.".into()
        }
        nexus_client::Error::Core(core) => match core.code.as_deref() {
            Some("person_required") => "Sign in with your own account to publish.".into(),
            _ => core.message.clone(),
        },
        other => other.to_string(),
    }
}

#[cfg(test)]
#[path = "import_setup_tests.rs"]
mod tests;
