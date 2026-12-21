//! What a window holds for one organization's sign-in, and the one step that lets go of it.
//!
//! The organization shown is its own model, [`OrgScope`]. It sends [`OrgScopeEvent`] when the organization changes. The
//! window's own fields still reset in `leave_org`, in a fixed order; a part that is its own model follows the event
//! (`follow_org`).
//!
//! A window leaves its organization four ways: the switcher (`switch_org`), a new sign-in over its account
//! (`Event::SignedIn` after another window's switch), an account read that names another organization, and sign-out or a
//! Gateway switch (`clear_session`). Each runs `leave_org`, so a field added here is forgotten on every way out. The next
//! organization's lists come back with `SignedIn` and `Event::Account` (`org_entered`).
//!
//! Late answers of the old sign-in are dropped where they land: Gateway's reads go through `Event::ReadSnapshot`, and a
//! Code access read names its credential (`CodeEvent::Access`).

use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use super::gateway_groups::GatewayGroups;
use super::overlay::OverlaySlot;
use super::project_page::{PageEvent, ProjectPage, Tab, Target};
use super::projects_mode::{Cloud, CloudLink};
use super::{View, Workspace, inbox_view, team_presence};
use crate::gateway::Account;
use crate::models::bots::{Bots, BotsGateway};
use crate::models::gateway_projects::ProjectsGateway;
use crate::models::projects_mode::{self, ProjectsEvent, ProjectsMode};
use crate::pages::bot_new::{NewBotEvent, NewBotForm};
use crate::services::project_memory::engine::SignIn;
use gpui_kit::*;

/// The open New bot dialog and the window's hold on what it says (dropped with it).
pub(super) struct NewBotOpen {
    pub(super) entity: Entity<NewBotForm>,
    _events: Subscription,
}

impl NewBotOpen {
    /// An open dialog on an empty form, for the Esc tests.
    #[cfg(test)]
    pub(super) fn sample(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let bots = cx.new(|_| Bots::default());
        let setup = crate::pages::bot_new::NewBotSetup {
            org_name: "Acme".into(),
            admin: false,
            projects: Vec::new(),
            timezone: "UTC".into(),
            catalog: std::rc::Rc::new(|_, _| Vec::new()),
            first_name: None,
            pay: None,
        };
        Self {
            entity: cx.new(|cx| NewBotForm::new(bots, setup, window, cx)),
            _events: Subscription::new(|| {}),
        }
    }
}

/// The organization a window shows, and what it read for that organization alone: who is signed in there, and who pays
/// and what was spent. It is its own model: `enter` and `leave` are the only ways the organization changes, and each
/// sends an [`OrgScopeEvent`]. The window holds it in [`OrgWindow`] and answers its events.
#[derive(Default)]
pub(super) struct OrgScope {
    /// Who is signed in and in which organization (`GET /v1/tenants/me`).
    account: Option<Account>,
    /// This window has had an account before: a later sign-in (another Gateway or organization) may open the last
    /// place again, as a launch's first window does ([`last_place::landing`]).
    had_account: bool,
    /// `GET /v1/spend` as last read, for the composer's pay notice (`pay_notice.rs`).
    spend: Option<serde_json::Value>,
    /// `GET /v1/people/me/budget` as last read: an owner's or admin's own month, for the composer's usage popover.
    own_budget: Option<serde_json::Value>,
}

/// How the organization changed (`OrgScope::enter`, `OrgScope::leave`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum OrgScopeEvent {
    /// The window shows organization `to` now. `from` is the organization shown just before, or None for the window's
    /// first account and for the first account after a `Left`.
    Changed { from: Option<String>, to: String },
    /// The window let go of organization `from` (None when no account was read yet): the account, the payer and the
    /// spend are gone. Every way out sends it, so a part that keeps a read for the organization drops it here.
    Left { from: Option<String> },
}

impl EventEmitter<OrgScopeEvent> for OrgScope {}

impl OrgScope {
    pub(super) fn account(&self) -> Option<&Account> {
        self.account.as_ref()
    }

    pub(super) fn had_account(&self) -> bool {
        self.had_account
    }

    pub(super) fn spend(&self) -> Option<&serde_json::Value> {
        self.spend.as_ref()
    }

    pub(super) fn own_budget(&self) -> Option<&serde_json::Value> {
        self.own_budget.as_ref()
    }

    /// The account was read. Another organization than the one shown sends `Changed`; the same one only takes the
    /// new read (a name or a role may have changed).
    pub(super) fn enter(&mut self, account: Account, cx: &mut Context<Self>) {
        let from = self.account.as_ref().map(|before| before.org.clone());
        let to = account.org.clone();
        self.account = Some(account);
        if from.as_deref() != Some(to.as_str()) {
            cx.emit(OrgScopeEvent::Changed { from, to });
        }
        cx.notify();
    }

    /// This window has had an account: later sign-ins land as a returning window does.
    pub(super) fn mark_had_account(&mut self) {
        self.had_account = true;
    }

    /// Forget the account and what was read for its organization, and send `Left`.
    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        self.forget_pays(cx);
        let from = self.account.take().map(|account| account.org);
        cx.emit(OrgScopeEvent::Left { from });
        cx.notify();
    }

    /// Who pays and what was spent belong to one organization: another one reads its own.
    pub(super) fn forget_pays(&mut self, cx: &mut Context<Self>) {
        self.spend = None;
        self.own_budget = None;
        cx.notify();
    }

    /// A spend read arrived. A failed read keeps the last one.
    pub(super) fn set_spend(&mut self, spend: serde_json::Value, cx: &mut Context<Self>) {
        self.spend = Some(spend);
        cx.notify();
    }

    /// An own budget read arrived. A failed read keeps the last one.
    pub(super) fn set_own_budget(&mut self, own: serde_json::Value, cx: &mut Context<Self>) {
        self.own_budget = Some(own);
        cx.notify();
    }
}

/// What a window holds for the organization it shows: the organization itself ([`OrgScope`]), the team, and its
/// Gateway projects. `leave_org` forgets all of it except `had_account` and `projects_mode`, which keys its own state by
/// account and organization and reads again on the next account.
pub(super) struct OrgWindow {
    /// The organization shown, and its account and spend reads. The window follows its events (`follow_org`).
    pub(super) entity: Entity<OrgScope>,
    pub(super) team_presence: team_presence::TeamPresence,
    /// Whether the organization's Gateway has projects on, and its projects: its own model (`models/projects_mode.rs`).
    pub(super) projects_mode: Entity<ProjectsMode>,
    /// The window's own state for the organization's projects: a name being edited in its row, and the project page
    /// over the main area (`project_ui.rs`).
    pub(super) project_ui: super::project_ui::ProjectUi,
    /// The organization's bots (`models/bots.rs`), only while `NEXUS_UI_BOTS` is on. It follows each account read and
    /// `Left` itself (`follow_org`, `sync_bots`), so `leave_org` does not list it.
    pub(super) bots: Option<Entity<Bots>>,
}

impl OrgWindow {
    /// No organization yet. Both models are the window's own, made before the window subscribes to them.
    pub(super) fn new(
        entity: Entity<OrgScope>,
        projects_mode: Entity<ProjectsMode>,
        bots: Option<Entity<Bots>>,
    ) -> Self {
        Self {
            entity,
            team_presence: Default::default(),
            projects_mode,
            project_ui: Default::default(),
            bots,
        }
    }

    /// Who is signed in and in which organization, while there is an account.
    pub(super) fn account<'a>(&self, cx: &'a App) -> Option<&'a Account> {
        self.entity.read(cx).account()
    }

    pub(super) fn had_account(&self, cx: &App) -> bool {
        self.entity.read(cx).had_account()
    }

    /// A test's fixture account, written as is: no event, as a field write before the model was its own.
    #[cfg(test)]
    pub(super) fn put_account(&self, account: Option<Account>, cx: &mut App) {
        self.entity.update(cx, |scope, cx| {
            scope.account = account;
            cx.notify();
        });
    }

    /// A test's fixture spend read, written as is.
    #[cfg(test)]
    pub(super) fn put_spend(&self, spend: Option<serde_json::Value>, cx: &mut App) {
        self.entity.update(cx, |scope, cx| {
            scope.spend = spend;
            cx.notify();
        });
    }
}

impl Workspace {
    /// Forget everything this window read for the organization it shows. Its chats' answers stop; what streamed stays on
    /// screen. Navigation and the open view stay: each way out decides where the window goes. A delete question at the
    /// foot of the window is its own view: this takes it away first.
    pub(super) fn leave_org(&mut self, cx: &mut Context<Self>) {
        self.dismiss_delete_notice(cx);
        self.cancel_live_chats(cx);
        self.chat_share = None;
        self.forget_org_pays(cx);
        self.forget_owner_cloud(cx);
        // Auto's preview and its pending answer were the old sign-in's.
        self.auto_route = Default::default();
        self.free_start_max = None;
        // The organization's own model forgets its account and sends `Left`: the open palette's search follows it
        // (`follow_org`).
        self.org_scope.entity.update(cx, |scope, cx| scope.leave(cx));
        // No organization's picks until the next one is entered: a pick made meanwhile is not saved under this one.
        crate::pages::subscriptions::leave_org();
        self.settings.clear_account();
        self.onboarding.forget_plans();
        self.chat_sessions.edit(cx, |sessions| *sessions = Default::default());
        self.chat_open.kept.clear();
        // The runner reads the next organization's when its scope changes (`CodeRunner::set_scope`).
        crate::live_fields::forget();
        self.projects.clear();
        self.code_list.archived.clear();
        self.code_list.archived_projects.clear();
        self.inbox_state = inbox_view::InboxState::new();
        self.org_scope.team_presence = Default::default();
        // A rename or a project page still open names the old organization's project.
        self.org_scope.project_ui = Default::default();
        self.chat_skills = Default::default();
        self.library.lists = None;
        // An artifact or a chat still opening answers for the old organization, and is dropped: nothing waits on it.
        self.library.opening = None;
        // The reader and the sessions that opened pages belong to the old organization too.
        self.library.reader = None;
        self.library.origins.clear();
        self.page_open.stop();
        // Each scope's parked artifact, and what is still asked for, are the old organization's.
        self.side.artifacts.clear();
        self.models_page.providers = None;
    }

    /// The window follows its organization's model: it redraws with it, and routes `Left` to the parts that are their
    /// own models. Resets of the window's own fields stay in `leave_org`, in order, before the next account arrives.
    pub(super) fn follow_org(scope: &Entity<OrgScope>, cx: &mut Context<Self>) -> [Subscription; 2] {
        [
            // Another account or organization changes the team presence's scope (`team_presence.rs`), and the chat's
            // skills are its own (`chat_skills.rs`).
            cx.observe(scope, |this, _, cx| {
                this.team_presence_changed(cx);
                this.read_chat_skills(cx);
                this.sync_bots(cx);
                cx.notify();
            }),
            cx.subscribe(scope, |this, _, event, cx| match event {
                // A search still on its way answers for the old organization.
                OrgScopeEvent::Left { .. } => {
                    if let Some(open) = this.overlay.palette() {
                        open.entity.update(cx, |palette, cx| palette.org_changed(cx));
                    }
                    if let Some(bots) = this.org_scope.bots.clone() {
                        bots.update(cx, |bots, cx| bots.leave(cx));
                    }
                }
                OrgScopeEvent::Changed { .. } => {}
            }),
        ]
    }

    /// The bots model follows the account: it enters the organization when bots show for this sign-in
    /// (`bots_rows::shown`), and leaves it when they do not. Without the model (`NEXUS_UI_BOTS` off) this does nothing.
    /// Entering the organization it already shows only takes the new gateway.
    pub(super) fn sync_bots(&mut self, cx: &mut Context<Self>) {
        let Some(bots) = self.org_scope.bots.clone() else {
            return;
        };
        let account = self.org_scope.account(cx);
        let org = account
            .filter(|account| {
                crate::models::bots_rows::shown(true, crate::services::config::bots_override(), account.bots_served)
            })
            .map(|account| account.org.clone());
        match (org, self.account_gateway()) {
            (Some(org), Some(gateway)) => {
                let gateway = Rc::new(gateway) as Rc<dyn BotsGateway>;
                bots.update(cx, |bots, cx| bots.enter(org, gateway, cx));
            }
            _ if bots.read(cx).org().is_some() => bots.update(cx, |bots, cx| bots.leave(cx)),
            _ => {}
        }
        // A bot's page stays only while bots show for this organization.
        if bots.read(cx).org().is_none() {
            if matches!(self.view, View::Bot(_)) {
                self.set_view(View::Chat, cx);
            }
            self.overlay.close_new_bot();
        }
    }

    /// Open bot `id`'s page (its sidebar row). Its page again does nothing; without bots shown, nothing opens.
    pub(super) fn open_bot(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(bots) = self.org_scope.bots.clone().filter(|_| self.bots_shown(cx)) else {
            return;
        };
        if matches!(&self.view, View::Bot(page) if page.read(cx).id() == id) {
            return;
        }
        let org_name: SharedString = self
            .org_scope
            .account(cx)
            .map(|account| account.org_name.clone().into())
            .unwrap_or_default();
        self.reset_chat(cx);
        let page = cx.new(|cx| crate::pages::bots::BotPage::new(bots, id.to_string(), org_name, cx));
        let links = super::bot_pay::links(cx.entity().downgrade());
        let composer = super::bot_pay::composer_links(cx.entity().downgrade());
        let projects = self.bot_projects(cx);
        let window = cx.entity().downgrade();
        // Overview's Project memory rows open their project's page on General.
        let open_project: crate::pages::bots::OpenProject = Rc::new(move |id, win, cx| {
            let row = format!("{}{id}", super::gateway_groups::GATEWAY_KEY);
            let _ = window.update(cx, |this, cx| this.open_project_page(&row, Tab::General, win, cx));
        });
        page.update(cx, |page, cx| {
            page.set_pay_links(links, cx);
            page.set_composer_links(composer, cx);
            page.set_projects(projects, cx);
            page.set_open_project(open_project);
        });
        self.set_view(View::Bot(page), cx);
        cx.notify();
    }

    /// The open bot page takes the organization's projects again: its Overview names projects and lists their
    /// repositories from them. Called on every change of the projects model; the same list changes nothing there.
    pub(super) fn sync_bot_projects(&mut self, cx: &mut Context<Self>) {
        let View::Bot(page) = &self.view else {
            return;
        };
        let page = page.clone();
        let projects = self.bot_projects(cx);
        page.update(cx, |page, cx| page.set_projects(projects, cx));
    }

    /// New bot: the dialog over the window (canvas 02). Only while bots show; the organization's Gateway projects are
    /// where the bot can work, and only an admin may pick the company as its owner.
    pub(super) fn open_new_bot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bots) = self.org_scope.bots.clone().filter(|_| self.bots_shown(cx)) else {
            return;
        };
        let account = self.org_scope.account(cx);
        let org_name: SharedString = account
            .map(|account| account.org_name.clone().into())
            .unwrap_or_default();
        let admin = account.is_some_and(|account| matches!(account.role.as_str(), "owner" | "admin"));
        let first_name = account
            .and_then(|account| account.name.split_whitespace().next())
            .map(str::to_string);
        let setup = crate::pages::bot_new::NewBotSetup {
            org_name,
            admin,
            projects: self.bot_projects(cx),
            timezone: crate::pages::bot_new::local_timezone(),
            catalog: super::bot_pay::catalog(cx.entity().downgrade()),
            first_name,
            pay: Some(super::bot_pay::links(cx.entity().downgrade())),
        };
        let entity = cx.new(|cx| crate::pages::bot_new::NewBotForm::new(bots, setup, window, cx));
        let events = cx.subscribe_in(&entity, window, |this, _, event: &NewBotEvent, _, cx| {
            this.overlay.close_new_bot();
            if let NewBotEvent::Made(id) = event {
                this.open_bot(id, cx);
            }
            cx.notify();
        });
        self.open_overlay(super::overlay::Overlay::NewBot(NewBotOpen {
            entity: entity.clone(),
            _events: events,
        }));
        entity.update(cx, |form, cx| form.focus(window, cx));
        cx.notify();
    }

    /// The organization's Gateway projects as New bot and a bot's Overview list them: where a bot can work, and the
    /// repositories a GitHub trigger can watch. Empty until they are read.
    fn bot_projects(&self, cx: &App) -> Vec<crate::pages::bot_new::ProjectChoice> {
        self.org_scope
            .projects_mode
            .read(cx)
            .gateway_projects()
            .map(|listed| {
                listed
                    .projects
                    .iter()
                    .map(|project| crate::pages::bot_new::ProjectChoice {
                        id: project.id.clone(),
                        name: project.name.clone(),
                        repos: project.repos.iter().map(|repo| repo.full_name.clone()).collect(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The New bot dialog over the window, while it is open.
    pub(super) fn render_new_bot(&self) -> Option<AnyElement> {
        let open = self.overlay.new_bot()?;
        // The form's menus draw on this layer too, after the dialog (`bot_new::select::drop_layer`).
        Some(
            deferred(open.entity.clone())
                .with_priority(crate::pages::bot_new::DIALOG_PRIORITY)
                .into_any_element(),
        )
    }

    /// While New bot is open it takes every key, so no window shortcut fires under it, and Escape goes to the form:
    /// it closes the Add menu or a trigger sheet first, then the dialog. `false` when the dialog is closed.
    pub(super) fn new_bot_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(entity) = self.overlay.new_bot().map(|open| open.entity.clone()) else {
            return false;
        };
        if key.key == "escape" && !key.modifiers.modified() {
            let closed_panel = entity.update(cx, |form, cx| form.close_panel(cx));
            if !closed_panel && !entity.read(cx).busy(cx) {
                self.overlay.close_new_bot();
                cx.notify();
            }
            cx.stop_propagation();
        }
        true
    }

    /// Whether the window shows bots now: the model exists (`NEXUS_UI_BOTS`) and entered an organization, which it does
    /// only where bots are on for the sign-in ([`Workspace::sync_bots`]).
    pub(super) fn bots_shown(&self, cx: &App) -> bool {
        self.org_scope
            .bots
            .as_ref()
            .is_some_and(|bots| bots.read(cx).org().is_some())
    }

    /// The window's account is `org`'s now (its first account, or a switch): new sessions start on the agent accounts
    /// `org` chose, and an agent it chose none for is asked for on New session. A personal organization never takes
    /// over a work login.
    pub(super) fn enter_org_accounts(&mut self, org: &str, cx: &mut Context<Self>) {
        // Tests never write the organization account choices.
        if cfg!(test) {
            return;
        }
        let entering = crate::pages::subscriptions::enter_org(org.to_string(), cx.background_executor());
        cx.spawn(async move |this, cx| {
            let saved = entering.await;
            let _ = this.update(cx, |this, cx| {
                match saved {
                    Ok(settings) => {
                        this.settings_saved(&settings);
                        this.plan_probe.forget();
                        this.probe_plans(cx);
                        this.recheck_readiness(cx);
                    }
                    Err(error) => eprintln!("nexus-desktop-gpui: could not apply the organization's accounts: {error}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The window shows another organization than before, after a switch or a failed one: read again what `leave_org`
    /// forgot and `SignedIn` does not read (the lists of the view on screen, and who may pay for a new session).
    pub(super) fn org_entered(&mut self, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        if let Some(runner) = &self.runner {
            runner.load_access();
        }
        self.refresh_code(cx);
        if self.sidebar.state(cx).archived_open {
            self.load_archived(cx);
        }
        match self.view {
            View::Inbox => self.reload_inbox(),
            View::Models => account_gateway.list_providers(),
            // Library reads again on every account (its audience labels name the organization).
            _ => {}
        }
    }

    /// The window follows its projects model: its parts redraw with the mode and the list, and this computer's folders
    /// link to a Gateway list when one arrives.
    pub(super) fn follow_projects(projects_mode: &Entity<ProjectsMode>, cx: &mut Context<Self>) -> [Subscription; 2] {
        [
            cx.observe(projects_mode, |this, _, cx| {
                // A bot's Overview names projects from the list: it follows each change.
                this.sync_bot_projects(cx);
                cx.notify();
            }),
            cx.subscribe(projects_mode, |this, _, event, cx| match event {
                ProjectsEvent::Listed => {
                    this.link_project_folders(cx);
                    this.read_linked_for_offer(cx);
                    super::gateway_project_delete::GatewayDelete::say_left(this, cx);
                }
                ProjectsEvent::Deleted(id) => super::gateway_project_delete::GatewayDelete::deleted(this, id, cx),
                // New project's dialog and Import's sheet were the last account's, or Gateway mode's.
                ProjectsEvent::Reset => {
                    this.groups.new_project = None;
                    this.groups.import_sheet = None;
                    this.groups.clone_here = None;
                    this.groups.gateway_delete = None;
                }
                ProjectsEvent::Made(id) => {
                    if this.groups.new_project.take().is_some() {
                        this.open_made_project(id, cx);
                    }
                }
            }),
        ]
    }

    /// The organization's name as the person reads it.
    pub(super) fn org_shown(&self, cx: &App) -> String {
        self.org_scope
            .account(cx)
            .map(|account| {
                if account.org_name.is_empty() {
                    account.org.clone()
                } else {
                    account.org_name.clone()
                }
            })
            .unwrap_or_default()
    }

    /// Whether the account is a personal organization (its projects are only the person's).
    pub(super) fn personal_org(&self, cx: &App) -> bool {
        self.org_scope.account(cx).is_some_and(|account| account.personal)
    }

    /// Who opens New project, for its dialog (`new_project::Who`).
    pub(super) fn project_who(&self, cx: &App) -> super::new_project::Who {
        let account = self.org_scope.account(cx);
        super::new_project::Who {
            org: self.org_shown(cx),
            personal_org: self.personal_org(cx),
            admin: account.is_some_and(|account| matches!(account.role.as_str(), "owner" | "admin")),
            name: account
                .map(|account| {
                    if account.name.is_empty() {
                        account.email.clone()
                    } else {
                        account.name.clone()
                    }
                })
                .unwrap_or_default(),
            id: account.and_then(|account| account.person_id.clone().or(account.user_id.clone())),
        }
    }

    /// Read the organization's linked repositories for the import offer, once per account, in both modes, when a
    /// folder here could join and the offer was not dismissed (`ProjectsMode::read_linked_for_offer`).
    pub(super) fn read_linked_for_offer(&mut self, cx: &mut Context<Self>) {
        let mode = self.org_scope.projects_mode.read(cx);
        let Some(scope) = mode.offer_scope() else {
            return;
        };
        if self.groups.groups.import_dismissed(&scope) || mode.linked_for_offer().is_some() {
            return;
        }
        // Local mode has no Gateway list: every folder here with a remote could join.
        let unplaced = if mode.mode().gateway() {
            self.gateway_view(cx).is_some_and(|view| view.unplaced())
        } else {
            crate::models::project_import::Inputs::local_unplaced(&self.projects)
        };
        if !unplaced {
            return;
        }
        let gateway = self.projects_gateway();
        self.org_scope
            .projects_mode
            .update(cx, |mode, cx| mode.read_linked_for_offer(gateway, cx));
    }

    /// Retry a made project's missing steps from its group's line (`ProjectsMode::retry_gap`).
    pub(super) fn retry_gap(&mut self, id: &str, cx: &mut Context<Self>) {
        let (org, gateway) = (self.org_shown(cx), self.projects_gateway());
        self.org_scope
            .projects_mode
            .update(cx, |mode, cx| mode.retry_gap(id, org, gateway, cx));
    }

    /// The account Gateway the projects model calls (`models/gateway_projects.rs`), while signed in.
    pub(super) fn projects_gateway(&self) -> Option<Rc<dyn ProjectsGateway>> {
        self.account_gateway()
            .map(|gateway| Rc::new(gateway) as Rc<dyn ProjectsGateway>)
    }

    /// The account was read: projects on or off for its organization (`models/projects_mode.rs`). Another account or
    /// organization draws its saved mode and list at once, then probes once.
    pub(super) fn projects_account_read(&mut self, account: &Account, cx: &mut Context<Self>) {
        let scope = projects_mode::scope(
            self.gateway.url(),
            account.person_id.as_deref(),
            account.user_id.as_deref(),
            &account.org,
        );
        // This sign-in's account, for an offline start whose account read fails (`projects_signed_in`), and the account
        // project memory syncs in. It is filed under the sign-in that read it, never one that came after the reply.
        let read = self
            .gateway_account_authority
            .as_ref()
            .and_then(|authority| self.gateway.account_for(authority));
        if let Some(scope) = scope.as_deref()
            && let Err(error) = super::memory_sign_in::record_scope(read.as_ref(), scope, projects_mode::remember)
        {
            eprintln!("nexus-desktop-gpui: projects account: {error}");
        }
        let gateway = self.projects_gateway();
        self.org_scope
            .projects_mode
            .update(cx, |mode, cx| mode.account_read(scope, gateway, cx));
    }

    /// Signed in, before the account is read: the account this sign-in was last in draws its saved mode and list.
    pub(super) fn projects_signed_in(&mut self, cx: &mut Context<Self>) {
        if self.org_scope.projects_mode.read(cx).scope().is_some() {
            return;
        }
        let remembered = self
            .gateway
            .marker()
            .and_then(|marker| projects_mode::remembered(self.gateway.url(), &marker));
        let gateway = self.projects_gateway();
        self.org_scope
            .projects_mode
            .update(cx, |mode, cx| mode.signed_in(remembered, gateway, cx));
    }

    /// Read the Gateway's projects again, unless a read is on its way.
    pub(super) fn projects_refresh(&mut self, cx: &mut Context<Self>) {
        let gateway = self.projects_gateway();
        self.org_scope
            .projects_mode
            .update(cx, |mode, cx| mode.refresh(gateway, cx));
    }

    /// Gateway mode, and the last read could not reach the Gateway: the offline line, and no writes.
    pub(super) fn projects_offline(&self, cx: &App) -> bool {
        self.org_scope.projects_mode.read(cx).offline()
    }

    /// The Gateway projects as the sidebar's groups (`gateway_groups.rs`); None in Local mode or before any list.
    pub(super) fn gateway_view<'a>(&'a self, cx: &'a App) -> Option<GatewayGroups<'a>> {
        GatewayGroups::new(
            self.org_scope.projects_mode.read(cx),
            &self.groups.groups,
            &self.projects,
        )
    }

    /// Rename Gateway project `id` to `to` (`ProjectsMode::rename`).
    pub(super) fn rename_gateway_project(&mut self, id: &str, to: String, cx: &mut Context<Self>) {
        let org = self.org_shown(cx);
        let gateway = self.projects_gateway();
        self.org_scope
            .projects_mode
            .update(cx, |mode, cx| mode.rename(id, to, org, gateway, cx));
    }

    /// Link this computer's folders to the Gateway projects by git remote (`ProjectsMode::link`), and write the links
    /// to the workbench store when they changed.
    pub(super) fn link_project_folders(&mut self, cx: &mut Context<Self>) {
        let code = self.code.as_ref();
        let folder = |local: &str| {
            code.and_then(|code| {
                code.project_folder(local)
                    .ok()
                    .map(|path| crate::pages::desktop_app::tilde(&path.to_string_lossy()).into())
            })
        };
        // A folder the person put in a project (Import) is linked as their own pick.
        let groups = &self.groups.groups;
        let picks = |local: &str| groups.gateway_link(local).map(str::to_string);
        let changed = self
            .org_scope
            .projects_mode
            .update(cx, |mode, _| mode.link(&self.projects, &picks, folder));
        // Every call, not only on a change: a sign-in again to the same account restarts the syncs. The syncs run
        // under this sign-in's account handle, and only for links read in the account recorded for it.
        let sign_in = self
            .account_gateway()
            .map(|account| Arc::new(super::memory_sign_in::MemorySignIn(account)) as Arc<dyn SignIn>);
        let mode = self.org_scope.projects_mode.read(cx);
        let current = mode
            .links()
            .filter(|(scope, _)| mode.scope() == Some(*scope) && mode.gateway_projects().is_some());
        let (account, memory) = match current {
            Some((scope, links)) => {
                let listed = mode.gateway_projects();
                let name = |id: &str| {
                    listed
                        .and_then(|listed| listed.projects.iter().find(|project| project.id == id))
                        .map(|project| project.name.clone())
                };
                let pairs = links
                    .iter()
                    .map(|link| (link.gateway_project_id.as_str(), link.local_project_id.as_str()));
                (
                    Some(scope.to_owned()),
                    crate::services::project_memory::linked::group(pairs, name),
                )
            }
            None => (None, Vec::new()),
        };
        crate::services::project_memory::linked::update(account, memory, sign_in, cx);
        let runner = self.runner.clone().map(|runner| runner as Rc<dyn LinkSink>);
        self.send_links(changed, runner, cx);
    }

    /// Send the window's `changed` links to the store through `runner`. Links found before the runner held the store
    /// (the window was read-only then) are written once it does: the next call with a runner sends them, once.
    pub(super) fn send_links(
        &mut self,
        changed: Option<(String, Vec<crate::models::project_store::AutoLink>)>,
        runner: Option<Rc<dyn LinkSink>>,
        cx: &mut Context<Self>,
    ) {
        let changed = self
            .org_scope
            .projects_mode
            .update(cx, |mode, _| match (changed, &runner) {
                (Some(changed), Some(_)) => Some(changed),
                (Some(_), None) => {
                    mode.mark_unwritten();
                    None
                }
                (None, Some(_)) => mode.take_unwritten(),
                (None, None) => None,
            });
        let (Some((scope, links)), Some(runner)) = (changed, runner) else {
            return;
        };
        let rows = link_rows(links, &self.groups.groups, crate::code::now_ms());
        runner.set_project_links(scope, rows);
    }

    /// How the project cloud parts are drawn (`projects_mode.rs`); `None` with no account in Local mode.
    pub(super) fn project_cloud(&self, cx: &App) -> Option<Cloud> {
        Cloud::of(self.org_scope.account(cx), self.org_scope.projects_mode.read(cx).mode())
    }

    /// Row `row`'s cloud parts: a Gateway project's group (Gateway mode), or a project on this computer (Local mode).
    /// None for a row with nothing to open.
    pub(super) fn project_link(&self, row: &str, cx: &Context<Self>) -> Option<CloudLink> {
        let cloud = self.project_cloud(cx)?;
        let mode = self.org_scope.projects_mode.read(cx);
        let setup = match cloud {
            Cloud::Available => {
                let id = super::gateway_groups::gateway_id(row)?;
                mode.gateway_projects()?
                    .projects
                    .iter()
                    .find(|project| project.id == id)?;
                mode.setup_of(id).cloned()
            }
            Cloud::Unavailable(_) => None,
        };
        let workspace = cx.entity().downgrade();
        let target = row.to_string();
        let github = workspace.clone();
        Some(CloudLink {
            cloud,
            setup,
            row: row.to_string(),
            open: Rc::new(move |tab, window, cx| {
                let _ = workspace.update(cx, |this, cx| this.open_project_page(&target, tab, window, cx));
            }),
            connect_github: Rc::new(move |window, cx| {
                if let Err(error) = github.update(cx, |this, cx| this.open_github_connection(window, cx)) {
                    eprintln!("nexus-desktop-gpui: open the GitHub connection: {error}");
                }
            }),
        })
    }

    /// Open row `row`'s project page on `tab` (`project_ui.rs`).
    pub(super) fn open_project_page(&mut self, row: &str, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_project_menu();
        let Some(cloud) = self.project_cloud(cx) else {
            return;
        };
        let target = match cloud {
            Cloud::Available => Target::Gateway {
                id: super::gateway_groups::gateway_id(row).unwrap_or(row).to_string(),
            },
            Cloud::Unavailable(line) => {
                let project = self.projects.iter().find(|project| project.id == row);
                Target::Local {
                    name: project.map_or_else(|| row.to_string(), |project| project.name.clone()),
                    folder: self.code.as_ref().and_then(|code| {
                        code.project_folder(row)
                            .ok()
                            .map(|path| crate::pages::desktop_app::tilde(&path.to_string_lossy()).into())
                    }),
                    line,
                }
            }
        };
        let org = self.org_shown(cx);
        // From the projects model, not the window's account field, which moves between shapes of `Workspace`.
        let person = self.org_scope.projects_mode.read(cx).person();
        let mode = self.org_scope.projects_mode.clone();
        let under = self.view_key(cx);
        let row = row.to_string();
        let host = cx.entity().downgrade();
        let page = cx.new(|cx| ProjectPage::new(row, target, tab, org, person, mode, under, host, window, cx));
        let subscription = cx.subscribe_in(&page, window, |this, _, event: &PageEvent, window, cx| match event {
            PageEvent::Closed => this.close_project_page(cx),
            PageEvent::ConnectGithub => this.open_github_connection(window, cx),
            PageEvent::Session { row, prompt } => {
                this.close_project_page(cx);
                this.open_new_code_in(row.clone(), window, cx);
                let prompt = prompt.clone();
                this.composer
                    .text
                    .update(cx, |state, cx| state.set_value(prompt, window, cx));
            }
            PageEvent::HereSession { local, prompt } => {
                this.close_project_page(cx);
                this.open_new_code_in(local.clone(), window, cx);
                // This session runs here, whatever the project's default; the default itself stays.
                this.cloud_ui.run_picked = true;
                this.leave_cloud(cx);
                let prompt = prompt.clone();
                this.composer
                    .text
                    .update(cx, |state, cx| state.set_value(prompt, window, cx));
            }
        });
        self.org_scope.project_ui.open(page, subscription);
        cx.notify();
    }

    pub(super) fn close_project_page(&mut self, cx: &mut Context<Self>) {
        if self.org_scope.project_ui.close() {
            cx.notify();
        }
    }

    /// The open project page as the main area, unless it went stale (`ProjectUi::shown`).
    pub(super) fn render_project_page(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (under, cloud) = (self.view_key(cx), self.project_cloud(cx));
        self.org_scope.project_ui.shown(under, cloud, cx)
    }

    /// What the main area shows, as a number: the view and, for a session, which one.
    fn view_key(&self, cx: &App) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::mem::discriminant(&self.view).hash(&mut hasher);
        match &self.view {
            View::Code(view) => view.id.hash(&mut hasher),
            View::Chat => self.open_chat.head(cx).id().hash(&mut hasher),
            View::Settings(section) => format!("{section:?}").hash(&mut hasher),
            View::Page(page) => format!("{page:?}").hash(&mut hasher),
            _ => {}
        }
        hasher.finish()
    }
}

/// The rows the store gets for the window's `links`. A pick keeps its revision and the time it was made, from `groups`:
/// a window that still holds a pick from before an unlink sends it older than the unlink, and the store leaves it out
/// (`project_links::replace_automatic`). A pick from an older file has revision 0 and counts as made before any unlink.
/// An automatic link is made `now`.
fn link_rows(
    links: Vec<crate::models::project_store::AutoLink>,
    groups: &crate::project_groups::Groups,
    now: i64,
) -> Vec<nexus_workbench::project_links::ProjectLink> {
    let signed = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
    links
        .into_iter()
        .map(|link| nexus_workbench::project_links::ProjectLink {
            linked_at: if link.manual {
                groups.gateway_linked_at(&link.local_project_id).map_or(0, signed)
            } else {
                now
            },
            rev: match link.manual {
                true => groups.gateway_link_rev(&link.local_project_id).map_or(0, signed),
                false => 0,
            },
            gateway_project_id: link.gateway_project_id,
            repo_key: link.repo_key,
            local_project_id: link.local_project_id,
            manual: link.manual,
        })
        .collect()
}

/// Where the window's links go: the runner, which writes them to the store (`project_links`).
pub(super) trait LinkSink {
    fn set_project_links(&self, scope: String, rows: Vec<nexus_workbench::project_links::ProjectLink>);
}

impl LinkSink for crate::code_run::CodeRunner {
    fn set_project_links(&self, scope: String, rows: Vec<nexus_workbench::project_links::ProjectLink>) {
        crate::code_run::CodeRunner::set_project_links(self, scope, rows);
    }
}

#[cfg(test)]
#[path = "project_store_tests.rs"]
mod project_store_tests;
