//! The open page's Share popover, as Claude's artifacts: it opens under the header's Share (`page_header.rs`) and
//! closes on Esc or a click outside. Its head says "Share this artifact", with a gear for the settings and Close. Under
//! a card with the page's kind and title, two tabs: Share (who has access and their roles, general access and Copy
//! link) and Export (the page as a file, and its source). The settings are "Always show the latest version" and when
//! the public link expires. The rules are in `page_share_access.rs`, the drawing in `page_share_view.rs`.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::sharing::Audience;
use serde_json::{Value, json};

use super::gateway_access::AccountGateway;
use super::library_view::actions::dialog::share::{active, blocked, choices, shares_path, word};
use super::page_share_access::{self as rules, Access, Expiry, Role};
use crate::gateway::Verb;
use crate::pages::download::{Saved, file_name, save_text};
use crate::pages::fetch;

/// The person sharing, as their account names them.
#[derive(Clone)]
pub(super) struct Sharer {
    pub(super) name: String,
    pub(super) email: String,
    /// The organization's name, for "Anyone at Nexus Labs".
    pub(super) org: String,
    /// A personal workspace has no organization to share with.
    pub(super) personal: bool,
    /// Their role in it, which the policy reads.
    pub(super) role: String,
}

/// The page the popover shares.
pub(super) struct SharedPage {
    pub(super) id: String,
    pub(super) title: SharedString,
    /// The version on screen: what readers see when they do not follow the latest, and what Export saves.
    pub(super) version: Option<u32>,
    /// Its address in Nexus UI, for the formats this app does not save.
    pub(super) link: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Share,
    Export,
}

pub(super) enum PageShareEvent {
    Close,
}

pub(super) struct PageShare {
    gateway: AccountGateway,
    pub(super) page: SharedPage,
    pub(super) sharer: Sharer,
    pub(super) focus: FocusHandle,
    pub(super) tab: Tab,
    /// The gear's settings show in place of the tabs.
    pub(super) settings: bool,
    pub(super) busy: bool,
    pub(super) ready: bool,
    pub(super) problem: Option<String>,
    /// What Export or Copy source last did.
    pub(super) note: Option<String>,
    pub(super) copied: bool,
    /// The page's active shares, newest first, and who they let in.
    shares: Vec<Value>,
    pub(super) access: Access,
    detail: Value,
    pub(super) policy: Value,
    /// (slug, name) and (email, name), to suggest and to name the rows.
    pub(super) teams: Vec<(String, String)>,
    pub(super) people: Vec<(String, String)>,
    /// The public link's expiry: `current` keeps the one it has, `` never, else a duration such as `7d`.
    pub(super) expiry: String,
    pub(super) input: Entity<InputState>,
    _input: Subscription,
}

impl EventEmitter<PageShareEvent> for PageShare {}

impl PageShare {
    pub(super) fn new(
        gateway: AccountGateway,
        page: SharedPage,
        sharer: Sharer,
        tab: Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Add people, teams or emails"));
        // Typing changes the suggestions under the field.
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        let _input = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.add_typed(window, cx);
            }
        });
        let mut this = Self {
            gateway,
            page,
            sharer,
            focus: cx.focus_handle(),
            tab,
            settings: false,
            busy: false,
            ready: false,
            problem: None,
            note: None,
            copied: false,
            shares: Vec::new(),
            access: Access::default(),
            detail: Value::Null,
            policy: Value::Null,
            teams: Vec::new(),
            people: Vec::new(),
            expiry: String::new(),
            input,
            _input,
        };
        this.load(cx);
        this
    }

    /// General access once read, for Share's icon in the header.
    pub(super) fn general(&self) -> Option<Option<Audience>> {
        self.ready.then(|| self.access.general.map(|(kind, _)| kind))
    }

    /// The page's format (`md`, `html`, `board`, `sheet`), once read.
    pub(super) fn format(&self) -> Option<&str> {
        self.detail["format"].as_str()
    }

    pub(super) fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(PageShareEvent::Close);
    }

    pub(super) fn show(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.settings = false;
        self.note = None;
        cx.notify();
    }

    pub(super) fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.settings = !self.settings;
        cx.notify();
    }

    /// Read the page, its shares, the organization's policy, and the teams and members to suggest.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.problem = None;
        let get = |path: String| self.gateway.request(Verb::Get, path, None);
        let detail = get(nexus_client::library::page(&self.page.id));
        let shares = get(shares_path(&self.page.id));
        let policy = get(nexus_client::team::ORG_SETTINGS.into());
        let teams = get(nexus_client::org_teams::TEAMS.into());
        let people = get(nexus_client::account::MEMBERS.into());
        fetch(
            cx,
            async move {
                let (detail, shares, policy, teams, people) = futures::join!(detail, shares, policy, teams, people);
                let (detail, shares, policy) = (detail?, shares?, policy?);
                // A personal workspace has no teams or members: then there is nothing to suggest.
                let (teams, people) = (teams.unwrap_or(Value::Null), people.unwrap_or(Value::Null));
                Ok::<_, String>(
                    json!({"detail": detail, "shares": shares, "policy": policy, "teams": teams, "people": people}),
                )
            },
            |this, answer, _| {
                this.busy = false;
                match answer {
                    Ok(answer) => {
                        this.detail = answer["detail"].clone();
                        this.policy = answer["policy"].clone();
                        this.teams = choices(&answer["teams"], "teams", "slug");
                        this.people = choices(&answer["people"], "members", "email");
                        this.read_shares(&answer["shares"]);
                        this.ready = true;
                    }
                    Err(error) => this.problem = Some(error),
                }
            },
        );
        cx.notify();
    }

    fn read_shares(&mut self, answer: &Value) {
        self.shares = active(answer);
        self.access = Access::read(&self.shares);
        // nosemgrep: rust-permissive-default -- a prefill; Gateway enforces the expiry the policy requires
        self.expiry = self
            .expiry_choices()
            .into_iter()
            .next()
            .map(|(value, _)| value)
            .unwrap_or_default();
    }

    fn public_share(&self) -> Option<&Value> {
        self.shares
            .iter()
            .find(|share| word(&share["audience"], "kind") == "public")
    }

    pub(super) fn expiry_choices(&self) -> Vec<(String, String)> {
        rules::public_expiry_choices(&self.policy, self.public_share())
    }

    fn expiry(&self) -> Expiry {
        Expiry::selected(&self.expiry, self.public_share())
    }

    /// Why general access `kind` is off for you, if it is.
    pub(super) fn blocked(&self, kind: Audience) -> Option<&'static str> {
        blocked(kind, &self.policy, &self.sharer.role)
    }

    /// Whether readers follow the latest version.
    pub(super) fn follows_latest(&self) -> bool {
        self.access.pin.is_none()
    }

    /// A row's name: a member's or a team's, else the id (a person outside is their email).
    pub(super) fn name_of(&self, kind: Audience, id: &str) -> String {
        let list = if kind == Audience::Teams {
            &self.teams
        } else {
            &self.people
        };
        list.iter()
            .find(|(known, _)| known == id)
            .map_or_else(|| id.to_string(), |(_, name)| name.clone())
    }

    /// The members and teams that match what is typed.
    pub(super) fn suggestions(&self, cx: &App) -> Vec<(Audience, String, String)> {
        let typed = self.input.read(cx).value();
        rules::suggestions(&typed, &self.people, &self.teams, &self.access, &self.sharer.email)
    }

    /// A suggestion picked: it gets access with the role of someone added.
    pub(super) fn add(&mut self, kind: Audience, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut target = self.access.clone();
        if target.member(kind, id).is_none() {
            target.set_member(kind, id, Some(rules::added_role()));
        }
        self.input.update(cx, |input, cx| input.set_value("", window, cx));
        self.apply(target, cx);
    }

    /// Enter in the field: each name, team or email typed, separated by commas, gets access.
    fn add_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).value().to_string();
        let mut target = self.access.clone();
        for part in typed.split([',', ';']).map(str::trim).filter(|part| !part.is_empty()) {
            let Some((kind, id)) = rules::resolve(part, &self.people, &self.teams) else {
                let problem = format!(
                    "No one at {} is named “{part}”. Type an email to add someone outside.",
                    self.sharer.org
                );
                return self.refuse(problem, cx);
            };
            if kind == Audience::External
                && let Some(reason) = self.blocked(kind)
            {
                return self.refuse(reason.into(), cx);
            }
            if !id.eq_ignore_ascii_case(&self.sharer.email) && target.member(kind, &id).is_none() {
                target.set_member(kind, &id, Some(rules::added_role()));
            }
        }
        self.input.update(cx, |input, cx| input.set_value("", window, cx));
        self.apply(target, cx);
    }

    fn refuse(&mut self, problem: String, cx: &mut Context<Self>) {
        self.problem = Some(problem);
        cx.notify();
    }

    /// A row's role menu: a new role, or none to remove their access.
    pub(super) fn set_role(&mut self, kind: Audience, id: &str, role: Option<Role>, cx: &mut Context<Self>) {
        let mut target = self.access.clone();
        target.set_member(kind, id, role);
        self.apply(target, cx);
    }

    /// General access: only people with access, anyone in the organization, or anyone with the link. The role stays
    /// when the new level allows it.
    pub(super) fn set_general(&mut self, kind: Option<Audience>, cx: &mut Context<Self>) {
        if let Some(reason) = kind.and_then(|kind| self.blocked(kind)) {
            return self.refuse(reason.into(), cx);
        }
        let role = self.access.general.map_or(Role::View, |(_, role)| role);
        let mut target = self.access.clone();
        target.general = kind.map(|kind| {
            let role = if rules::roles(kind).contains(&role) {
                role
            } else {
                Role::View
            };
            (kind, role)
        });
        self.apply(target, cx);
    }

    pub(super) fn set_general_role(&mut self, role: Role, cx: &mut Context<Self>) {
        let mut target = self.access.clone();
        if let Some((_, general)) = &mut target.general {
            *general = role;
        }
        self.apply(target, cx);
    }

    /// The gear's "Always show the latest version": off pins the version on screen for every reader.
    pub(super) fn set_follow_latest(&mut self, on: bool, cx: &mut Context<Self>) {
        let latest = self.detail["latestVersion"].as_u64().unwrap_or(1);
        let mut target = self.access.clone();
        target.pin = (!on).then(|| self.page.version.map_or(latest, u64::from));
        self.apply(target, cx);
    }

    /// The gear's "Public link expires": the public link, if there is one, is shared again with it.
    pub(super) fn set_expiry(&mut self, value: String, cx: &mut Context<Self>) {
        self.expiry = value;
        self.apply(self.access.clone(), cx);
    }

    /// Write the shares that hold `target`: create the new ones first, then revoke the ones they replace, as Nexus UI
    /// does. A share that could not be made keeps the ones it would replace. The shares are read again after, so the
    /// popover shows what Gateway kept.
    fn apply(&mut self, target: Access, cx: &mut Context<Self>) {
        if self.busy || !self.ready {
            return;
        }
        let (create, revoke) = rules::plan(&self.shares, target.bodies(&self.expiry()));
        self.access = target;
        self.problem = None;
        self.copied = false;
        if create.is_empty() && revoke.is_empty() {
            return cx.notify();
        }
        self.busy = true;
        let gateway = self.gateway.clone();
        let page = self.page.id.clone();
        fetch(
            cx,
            async move {
                let mut failed = None;
                for body in create {
                    let path = nexus_client::library::page_share(&page);
                    if let Err(error) = gateway.request(Verb::Post, path, Some(body)).await {
                        failed = Some(error);
                        break;
                    }
                }
                if failed.is_none() {
                    for id in revoke {
                        let path = nexus_client::library::artifact(&id);
                        if let Err(error) = gateway.request(Verb::Delete, path, None).await {
                            failed = Some(format!("An earlier share could not be revoked: {error}"));
                        }
                    }
                }
                let shares = gateway.request(Verb::Get, shares_path(&page), None).await?;
                Ok::<_, String>(json!({"shares": shares, "failed": failed}))
            },
            |this, answer, _| {
                this.busy = false;
                this.gateway.load_library(Some(this.sharer.org.clone()));
                match answer {
                    Ok(answer) => {
                        this.read_shares(&answer["shares"]);
                        this.problem = answer["failed"].as_str().map(String::from);
                    }
                    Err(error) => this.problem = Some(error),
                }
            },
        );
        cx.notify();
    }

    /// Copy link: the link `rules::copy_link` picks.
    pub(super) fn copy_link(&mut self, cx: &mut Context<Self>) {
        if let Some(url) = rules::copy_link(&self.shares, &self.gateway.site_url()) {
            cx.write_to_clipboard(ClipboardItem::new_string(url));
            self.copied = true;
            cx.notify();
        }
    }

    /// Whether Copy link has a link to copy.
    pub(super) fn has_link(&self) -> bool {
        rules::copy_link(&self.shares, &self.gateway.site_url()).is_some()
    }

    fn version(&self) -> String {
        self.page
            .version
            .map_or_else(|| "latest".into(), |version| version.to_string())
    }

    /// Save the version on screen as `format` (`html` or `svg`), where the person picks.
    pub(super) fn export(&mut self, format: &'static str, cx: &mut Context<Self>) {
        let path = nexus_client::library::page_export(&self.page.id, format, self.version());
        self.save(path, rules::file_name(&self.page.title, format), cx);
    }

    /// Save the source of the version on screen, where the person picks.
    pub(super) fn download_source(&mut self, cx: &mut Context<Self>) {
        let path = nexus_client::library::page_source(&self.page.id, self.version());
        let name = rules::file_name(&self.page.title, rules::source_extension(self.format()));
        self.save(path, name, cx);
    }

    fn save(&mut self, path: String, name: String, cx: &mut Context<Self>) {
        self.note = Some("Exporting…".into());
        save_text(cx, self.gateway.text(path), name, |this: &mut Self, saved, _| {
            this.note = match saved {
                Saved::File { path, .. } => Some(format!("Saved {}.", file_name(&path))),
                Saved::Cancelled => None,
                Saved::Failed(error) => Some(error),
            };
        });
        cx.notify();
    }

    /// Copy the source of the version on screen.
    pub(super) fn copy_source(&mut self, cx: &mut Context<Self>) {
        let request = self
            .gateway
            .text(nexus_client::library::page_source(&self.page.id, self.version()));
        cx.spawn(async move |this, cx| {
            let answer = request.await;
            this.update(cx, |this, cx| {
                this.note = Some(match answer {
                    Ok(source) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(source));
                        "Source copied.".into()
                    }
                    Err(error) => error,
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
