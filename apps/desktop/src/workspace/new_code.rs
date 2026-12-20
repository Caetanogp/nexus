//! A new session, as the Nexus app's launch screen (`desktop/src/workbench/new-session.tsx`): the Nexus mark, "What
//! should we build?", and the context row under it (the project, the workspace and where it runs, as quiet chips with
//! menus). The composer follows, with one model chip in its bar (it opens the model panel: the agent and its model,
//! who pays, the reasoning and the permissions), and under it the project's three latest sessions. Enter starts the session and opens it.
//!
//! It is the only New session screen: "No project" is the project menu's first choice, and picking it, a project
//! or a machine changes the context row only. A session with no project starts as a project session does, on an empty
//! workspace: nothing is cloned. Each pick is remembered per organization, as the Nexus app's `session-defaults.ts`
//! does, in this build's own settings file.

use crate::agents::modes::{MODES, local_plan_agent, mode_for_agent};
use crate::ui::tooltip::Tip as _;
use crate::workspace::MenuTrigger;
use crate::workspace::menu_item_hover;
use crate::workspace::overlay::{Overlay, OverlaySlot};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_task::SpawnBoxed;
use nexus_workbench::driver::label;
#[cfg(test)]
use nexus_workbench::event::Via;
use nexus_workbench::event::{Effort, PermissionMode, SessionAgent};
#[cfg(test)]
use nexus_workbench::project_defaults::{ProjectDefaults, Workspace as WorksIn};
#[cfg(test)]
use serde_json::{Value, json};

use super::code_dock::{effort, menu_box};
use super::model_menu::{harness_mark, maker_mark, provider_model_maker};
use super::place_links::{LinkNote, MissingRepo};
#[cfg(test)]
pub(super) use super::project_menu::ProjectPick;
use super::project_menu::{Badge, pick_row};
use super::usage_meter::{PlanRead, composer_plan_source, unreported_plan_note};
use super::{Auth, Place, View, Workspace, run_place};
pub(super) use crate::agents::agent_maker;
#[cfg(test)]
use crate::code_run::AgentAccess;
use crate::code_run::{NewSession, Payer};
use crate::motion;
use crate::palette::Palette;
pub(super) use nexus_desktop_new_session::chips::{cloud_closed, toolbar_chip, usage_donut};
use nexus_desktop_new_session::chips::{effort_name, home_note};
#[cfg(test)]
pub(super) use nexus_desktop_new_session::form::RowPay;
pub(super) use nexus_desktop_new_session::form::{
    CodeForm, LaunchList, LaunchRow, LocalProviderChoice, PanelPick, PickerGroup, RowNames, SessionPick, SessionUpdate,
    default_name, listed_pick_in, plan_only, project_pick, source_at,
};
use nexus_desktop_new_session::host::{ModelPanelHost, NewSessionHost};
use nexus_desktop_new_session::machine_menu::{MachineMenu, MachinePick, render_machine_menu};
pub(super) use nexus_desktop_new_session::menus::{DROP, LaunchMenu, menu_by_chip, menu_under_box, model_panel_width};
use nexus_desktop_new_session::model_detail::{DetailLook, DetailPick, ModeLook, ProviderLook, render_model_detail};
use nexus_desktop_new_session::model_panel::{
    PanelParts, enter_hint, panel_keys, render_model_panel, render_model_status,
};
use nexus_desktop_new_session::model_row::{ModelRowLook, render_model_row};
use nexus_desktop_new_session::model_rows::{
    render_auto_any_row, render_empty, render_gap, render_heading, render_more_models_row, render_pinned_note,
};
use nexus_desktop_new_session::panel_state::{self, PanelEffect, PanelEvent, PanelView, Place as PanelPlace};
use nexus_desktop_new_session::where_line::{WhereLook, render_where_line};
use nexus_desktop_new_session::workspace_menu::{WorkspacePick, render_workspace_menu};

mod who_pays;

/// How many of the project's sessions show under the composer.
const RECENTS: usize = 3;

impl Workspace {
    pub(super) fn session_pick_org(&self, cx: &App) -> Option<String> {
        self.org_scope
            .account(cx)
            .map(|account| account.org.clone())
            .or_else(|| crate::desktop_settings::load().org)
    }

    /// Keep an open session's model pick in this organization's defaults, even when New session has not opened yet.
    pub(super) fn accept_session_pick(&mut self, org: Option<String>, pick: SessionPick) {
        let SessionPick { agent, model } = pick;
        let revisions = &self.code_form.pick_revisions;
        let Some(pair) = model
            .filter(|pick| revisions.models.get(&agent) == Some(&pick.revision))
            .map(|pick| pick.value)
        else {
            return;
        };
        if let Some(org) = org {
            if matches!(self.view, View::NewCode) {
                let form = &mut self.code_form;
                if form.org.as_deref() == Some(org.as_str()) {
                    if form.agent == agent {
                        form.preserved_model_pick = Some((form.agent, form.model.clone(), form.effort));
                    }
                    form.store_session_pick(agent, pair);
                } else {
                    let mut defaults = CodeForm::default();
                    defaults.restore(&org);
                    defaults.remember_session_pick(agent, pair);
                }
            } else {
                self.code_form.restore(&org);
                self.code_form.remember_session_pick(agent, pair);
            }
        }
    }

    /// New session (the sidebar's row, Ctrl+N), as the Nexus app's `new-session.tsx`: always the same screen. Its
    /// context row starts on the project last picked, else the first project, else No project when the person last
    /// picked it or has no project and did not pick Cloud (Cloud needs no project here: its repositories come from
    /// GitHub).
    pub(super) fn start_new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.groups.section_pending = None;
        if self.is_local() {
            self.open_new_code(window, cx);
            return;
        }
        // Before the projects are read (the launch lands as soon as the account is known), "no project" may be wrong:
        // `settle_new_session` picks again once they are, while the screen is still untouched.
        self.new_session_unsettled = !self.code_list.loaded;
        self.groups.pending = None;
        let fresh = !matches!(self.view, View::NewCode);
        self.open_new_code(window, cx);
        // It opens on this computer. A draft kept there keeps the Cloud it was written for.
        if fresh && self.cloud_ui.on && self.composer.text.read(cx).value().trim().is_empty() {
            self.leave_cloud(cx);
        }
        self.code_form.plain = self.new_session_plain(cx);
        cx.notify();
    }

    /// A new session with no project, from a place that names none (New chat in the tray, a plain project's "+").
    pub(super) fn new_plain_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.groups.section_pending = None;
        if self.is_local() {
            self.open_new_code(window, cx);
            return;
        }
        self.groups.pending = None;
        self.open_new_code(window, cx);
        self.code_form.plain = true;
        self.plain_on_cloud(window, cx);
        cx.notify();
    }

    /// New chat runs on Cloud by default, where this build reaches it.
    fn plain_on_cloud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.code_form.plain && !self.cloud_ui.on && crate::cloud::get().is_some() {
            self.pick_cloud(window, cx);
        }
    }

    /// Whether New session opens with No project: the person last picked it, or has no project and did not pick Cloud.
    fn new_session_plain(&self, cx: &App) -> bool {
        let org = self.org_scope.account(cx).map(|account| account.org.clone());
        let plain = org.is_some_and(|org| crate::paths::new_session_defaults(&org)["plain"] == true);
        let none = self
            .projects
            .iter()
            .all(|project| project.empty_workspace || run_place::on_cloud_machine(self, project));
        plain || (none && !self.cloud_ui.on)
    }

    /// Once the projects are read, a New session opened before them picks its context row again, so the launch and a
    /// later click show the same row. Only while nothing was typed, attached or opened there yet. The list's read
    /// calls it as it lands (`refresh_code_overview`): that is the only change that settles it.
    pub(super) fn settle_new_session(&mut self, cx: &mut Context<Self>) {
        if !self.new_session_unsettled || !self.code_list.loaded {
            return;
        }
        self.new_session_unsettled = false;
        if !matches!(self.view, View::NewCode) || self.groups.pending.is_some() {
            return;
        }
        let untouched = self.composer.text.read(cx).value().trim().is_empty()
            && self.draft.is_empty()
            && self.composer.state(cx).attaching == 0
            && self.overlay.launch_menu().is_none();
        let plain = self.new_session_plain(cx);
        if untouched && self.code_form.plain != plain {
            self.code_form.plain = plain;
            cx.notify();
        }
    }

    pub(super) fn open_new_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.connection_save_pending(cx) {
            self.local_mode.connection = None;
        }
        if self.is_local()
            && !matches!(self.view, View::NewCode)
            && let Some(draft) = &self.code_form.starting
        {
            let draft = draft.clone();
            if self.code_form.finish_first_provider() {
                self.local_mode.pending_first_provider = Some(draft);
            }
        }
        self.open_new_code_form(window, cx);
    }

    pub(super) fn open_new_code_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.view, View::NewCode) {
            self.restore_kept_start(window, cx);
            self.focus_composer(window, cx);
            cx.notify();
            return;
        }
        self.visit(Place::NewCode, cx);
        self.reset_chat(cx);
        self.set_view(View::NewCode, cx);
        // The project's cloud default is set by what opened it (`cloud_default.rs`).
        self.cloud_ui.project = None;
        self.cloud_ui.run_picked = false;
        self.load_diff_comments(cx);
        self.open_chat
            .edit_head(cx, |head| head.set_title(SharedString::default()));
        let org = self
            .org_scope
            .account(cx)
            .map(|account| account.org.clone())
            .or_else(|| crate::desktop_settings::load().org);
        if !self.is_local()
            && let Some(org) = org
        {
            self.code_form.restore(&org);
        }
        self.code_form.project = self.opening_project();
        self.code_form.use_project();
        // Read the repository's bases now: a repository with no commit offers the project folder, not a worktree.
        self.read_bases(cx);
        self.code_form.starting = None;
        self.code_form.api_once = false;
        self.code_form.fast = false;
        self.probe_plans(cx);
        self.probe_readiness(cx);
        self.check_claude_trust(cx);
        self.refresh_auto_route(cx);
        self.refresh_harness(cx);
        if let Some(runner) = &self.runner {
            runner.load_agents();
            runner.load_access();
        }
        self.sync_draft(window, cx);
        // A failed cloud start restores into this target's draft.
        self.restore_kept_start(window, cx);
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// The New session form's project must be one of `projects`. When the list changes under an open form (the
    /// organization's store just read), a pick that is gone gives way to the project the form opens on. One that is still
    /// there stays, on another session's machine too: the person put it there.
    pub(super) fn repick_new_code_project(&mut self) {
        if !matches!(self.view, View::NewCode) {
            return;
        }
        let kept = self.code_form.project.as_deref().is_some_and(|id| {
            self.projects
                .iter()
                .any(|project| project.id == id && !project.empty_workspace)
        });
        let pick = self.opening_project();
        if !kept && pick != self.code_form.project {
            self.code_form.project = pick;
            self.code_form.use_project();
        }
    }

    /// The project New session opens on (`project_pick`).
    fn opening_project(&self) -> Option<String> {
        project_pick(self.code_form.project.as_deref(), &self.projects, |machine| {
            run_place::is_cloud_machine(self, machine)
        })
    }

    /// A later launch: a plain one brings the window forward, a prompt link opens too once the account is known.
    pub(super) fn arrived(&mut self, arrival: crate::links::Arrival, window: &mut Window, cx: &mut Context<Self>) {
        window.activate_window();
        if let crate::links::Arrival::Link(url) = arrival {
            if self.is_local() || self.org_scope.account(cx).is_some() {
                self.open_launch_link(&url, window, cx);
            } else {
                self.pending_links.push(url);
            }
        }
    }

    pub(super) fn open_launch_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Signed out, the sign-in page shows: the link waits, and opens with the next account (`Event::Account`).
        // Local waits for no sign-in: the link says it needs an account (`open_prompt_link`).
        if !matches!(self.auth, Auth::SignedIn) && !self.is_local() {
            self.pending_links.push(url.to_string());
            return;
        }
        // An item from the catalog: Bring your setup shows it with Add to Nexus (`import_setup_install.rs`).
        if nexus_desktop_core::install_link::is_install(url) {
            if matches!(self.auth, Auth::SignedIn) {
                crate::pages::import_setup_install::hand_over(url, cx);
                self.open_native(crate::pages::PageId::ImportSetup, window, cx);
            } else {
                self.show_notice(
                    "Sign in to Nexus, then open the link again.",
                    None,
                    std::time::Duration::from_secs(8),
                    cx,
                );
            }
            return;
        }
        if crate::links::is_agent_setup(url) {
            if matches!(self.auth, Auth::SignedIn) {
                self.open_native(crate::pages::PageId::Agents, window, cx);
            }
            return;
        }
        self.open_prompt_link(url, window, cx);
    }

    /// Opens New session with a prompt link's draft: its prompt, the project with its repository, its agent and model.
    /// It never sends (`openPromptLink` in the Nexus app).
    pub(super) fn open_prompt_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.auth, Auth::SignedIn) {
            if self.is_local() {
                self.show_notice(
                    "Sign in to Nexus, then open the link again.",
                    None,
                    std::time::Duration::from_secs(8),
                    cx,
                );
            } else {
                // It opens after the sign-in by itself, as a launch link does.
                self.pending_links.push(url.to_string());
            }
            return;
        }
        let link = match crate::links::read(url) {
            Ok(link) => link,
            Err(problem) => {
                self.open_new_code(window, cx);
                self.link_note = LinkNote::new(vec![problem.to_string()], None);
                cx.notify();
                return;
            }
        };
        self.open_new_code(window, cx);
        let mut notes = link.notes.clone();
        let mut missing = None;
        if let Some(repo) = &link.repo {
            // Pinned first, then the one worked in last (`projectsFor`): `projects` is in that order already.
            // A checkout on another session's cloud machine is not one of them.
            let offered = |project: &&crate::code::CodeProject| !run_place::on_cloud_machine(self, project);
            let found = self.projects.iter().filter(offered).find(|project| {
                project
                    .remotes
                    .iter()
                    .filter_map(|remote| crate::links::repo_ref(remote))
                    .any(|remote| &remote == repo)
            });
            match found {
                Some(project) => {
                    self.code_form.project = Some(project.id.clone());
                    self.code_form.plain = false;
                    self.code_form.use_project();
                }
                // The note leads with it, and offers to clone it or to pick a project (`place_links.rs`).
                None => missing = Some(MissingRepo::new(&repo.host, &repo.path)),
            }
        }
        if let Some(agent) = link.agent
            && agent != self.code_form.agent
        {
            self.code_form.take_agent(agent);
        }
        if let Some(model) = link.model {
            self.code_form.effort = effort::effort_after_model_change(
                self.code_form.agent,
                &self.agent_catalog(self.code_form.agent),
                Some(&model),
                effort::ModelEffort::Unlinked(self.code_form.effort),
            );
            self.code_form.model = Some(model);
        }
        let prompt = link.prompt;
        // New session's one draft (`open_new_code` showed it): the link's prompt meets it.
        // A different draft already here goes to the stash first, so nothing typed is lost.
        if self.stash_for_link(&prompt, cx) {
            notes.push(format!(
                "Your earlier draft is in the stash ({}).",
                crate::shortcut_label::label(super::stash::STASH_KEY)
            ));
        }
        self.composer
            .text
            .update(cx, |state, cx| state.set_value(prompt, window, cx));
        self.link_note = LinkNote::new(notes, missing);
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// `probe_plans` on a Code session or the New session form, the views whose composer shows the plans. Not
    /// drawing: the view changing, a model or project picked, the Code list landing and the working tick call it.
    pub(super) fn probe_plans_in_view(&mut self, cx: &mut Context<Self>) {
        if matches!(self.view, View::Code(_) | View::NewCode) {
            super::account_names::read(self, cx);
            self.probe_plans(cx);
        }
    }

    /// Reads plans on this computer for local and cloud sessions, or on the selected SSH server.
    pub(super) fn probe_plans(&mut self, cx: &mut Context<Self>) {
        if self.connection_open() {
            return;
        }
        let host = self
            .code_session()
            .and_then(|session| session.machine.clone())
            .or_else(|| {
                if matches!(self.view, View::NewCode) {
                    run_place::start_project(self).and_then(|project| project.machine.clone())
                } else {
                    None
                }
            });
        let cloud = host.as_deref().is_some_and(|id| self.machine_source.is_cloud(id));
        let host = super::plan_host::remote(host, |id| self.machine_source.is_cloud(id));
        self.plan_probe.follow(&host);
        self.plan_probe
            .see_book(crate::plan_book::changes(), crate::plan_book::shown);
        let idle_antigravity = self
            .code_session()
            .filter(|session| {
                session.agent == nexus_workbench::event::SessionAgent::Antigravity
                    && session.status != crate::code::Status::Running
            })
            .map(|session| session.updated_at);
        let allow_live_probe = host.is_none()
            && matches!(self.view, View::Code(_) | View::NewCode)
            && self.composer_plan().is_some_and(|(source, _, _)| {
                matches!(source, nexus_workbench::allowance::Source::Plan(agent)
                    if nexus_workbench::harness::harness(agent).reads_plan_on_demand())
            });
        if !self.plan_probe.due(idle_antigravity, allow_live_probe) {
            return;
        }
        if cloud {
            self.read_cloud_claude(cx);
        }
        let local = host.is_none();
        let reading = cx.spawn(async move |this, cx| {
            let plans = match host {
                Some(host) => {
                    let read = crate::machines::get().call(&host, "wb_plans", serde_json::json!({}));
                    crate::code_run::runtime()
                        .spawn_boxed(async move {
                            match tokio::time::timeout(std::time::Duration::from_secs(25), read).await {
                                Ok(Ok(Ok(value))) => serde_json::from_value(value).map_err(|error| error.to_string()),
                                Ok(Ok(Err(error))) => Err(error),
                                _ => Err("The server's plan reading was lost or timed out.".into()),
                            }
                        })
                        .await
                        .unwrap_or_else(|error| Err(error.to_string()))
                }
                // Each agent's plan shows as it answers, so a slow or stuck agent holds back none of the others.
                None => {
                    use futures::StreamExt;
                    let (send, mut progress) = futures::channel::mpsc::unbounded();
                    let probe =
                        cx.background_spawn(
                            async move { crate::pages::subscriptions::probe_each(send, allow_live_probe) },
                        );
                    let mut last = None;
                    while let Some(read) = progress.next().await {
                        let open = this.update(cx, |this, cx| {
                            this.plan_probe.progress(&read);
                            this.refresh_auto_route(cx);
                            cx.notify();
                        });
                        if open.is_err() {
                            return;
                        }
                        last = Some(read);
                    }
                    probe
                        .await
                        .map(|()| last.map(|read| read.over(&[])).unwrap_or_default())
                }
            };
            // Bots run on this computer's logins: the claims pick one from this read (`bot_pay::plan_logins`).
            if local && let (Ok(plans), Some(cloud)) = (&plans, crate::cloud::get()) {
                let switching = crate::pages::subscriptions::switching(SessionAgent::Claude);
                cloud.set_plan_logins(super::bot_pay::plan_logins(plans, switching, crate::code::now_ms()));
            }
            let _ = this.update(cx, |this, cx| {
                this.plan_probe.finish(plans);
                this.refresh_auto_route(cx);
                cx.notify();
            });
        });
        self.plan_probe.run(reading);
    }

    /// Reads whether this computer saved the Claude sign-in it puts on cloud machines (`plan_host.rs`).
    fn read_cloud_claude(&mut self, cx: &mut Context<Self>) {
        let Some(cloud) = crate::cloud::get() else {
            self.plan_probe.set_cloud_claude(false);
            return;
        };
        let account = crate::code_run::runtime().spawn_boxed(async move { cloud.account().await });
        cx.spawn(async move |this, cx| {
            let saved = account.await.is_ok_and(|account| account.claude.connected);
            let _ = this.update(cx, |this, cx| {
                this.plan_probe.set_cloud_claude(saved);
                cx.notify();
            });
        })
        .detach();
    }

    /// The selected session or draft's payer, its plan as read, and whether a usage limit already stopped it.
    pub(super) fn composer_plan(&self) -> Option<(nexus_workbench::allowance::Source, PlanRead<'_>, bool)> {
        use nexus_workbench::allowance::{self, Login, Source};
        let session = self.code_session();
        if session.map_or(self.code_form.provider.is_some(), |session| session.saved_provider) {
            return None;
        }
        let (agent, via, connection, login, limited) = match session {
            Some(session) => {
                let selected = session
                    .connection
                    .as_ref()
                    .map_or(session.account.as_deref(), |c| c.selected_account.as_deref());
                let cloud = session.machine.as_deref().filter(|id| self.machine_source.is_cloud(id));
                (
                    session.agent,
                    session.via,
                    session.connection.as_deref(),
                    match cloud {
                        Some(machine) => super::cloud_plan_login::session_login(self, machine, selected),
                        None => Login::Of(selected),
                    },
                    session.limited.is_some(),
                )
            }
            None => (
                self.code_form.agent,
                self.code_form.effective_via(),
                None,
                Login::NewSession,
                false,
            ),
        };
        let (source, not_reported) = composer_plan_source(agent, via, connection)?;
        if let Some(read) = not_reported {
            return Some((source, read, limited));
        }
        // A provider plan is not read for Nexus-routed calls, including their loading and failure states.
        let read = match self.plan_probe.reading() {
            _ if source == Source::Nexus => PlanRead::Read(None),
            None => PlanRead::Checking,
            Some(Err(error)) => PlanRead::Failed(error),
            Some(Ok(plans)) => {
                let email = connection
                    .and_then(|c| c.account.as_ref())
                    .and_then(|a| a.email.as_deref())
                    .filter(|_| nexus_workbench::harness::harness(agent).plan_reading_matches_email());
                match allowance::plan_for(plans, agent, login, email) {
                    // Its agent has not answered yet; the other agents' plans are already read.
                    None if self.plan_probe.waiting().contains(&agent) => PlanRead::Checking,
                    plan if session
                        .and_then(|session| session.machine.as_deref())
                        .is_some_and(|id| self.machine_source.is_cloud(id))
                        && !super::plan_host::cloud_reading_is_ours(
                            agent,
                            email,
                            plan.and_then(|p| p.email.as_deref()),
                            self.plan_probe.cloud_claude(),
                        ) =>
                    {
                        PlanRead::NotReported(agent)
                    }
                    plan => PlanRead::Read(plan),
                }
            }
        };
        Some((source, read, limited))
    }

    /// The selected session or draft's payer and tightest plan limit.
    fn composer_allowance(
        &self,
    ) -> Option<(
        nexus_workbench::allowance::Source,
        nexus_workbench::allowance::Reading<'_>,
        bool,
    )> {
        use nexus_workbench::allowance::{self, Reading};
        let (source, read, limited) = self.composer_plan()?;
        let model = self.composer_model();
        let reading = match read {
            PlanRead::Checking => Reading::Checking,
            PlanRead::Failed(_) => Reading::Failed,
            PlanRead::NotReported(_) => Reading::NotReported,
            PlanRead::Read(plan) => {
                Reading::Read(allowance::limiting_for(plan, model.as_deref(), crate::code::now_ms()))
            }
        };
        Some((source, reading, limited))
    }

    /// The model the selected session runs (as its agent reported it, else as picked), or the new session's pick: an
    /// Antigravity plan's limit is its model's group. None: the agent's default, not known here.
    fn composer_model(&self) -> Option<String> {
        match self.code_session() {
            Some(session) => session
                .connection
                .as_ref()
                .and_then(|connection| connection.model.clone())
                .or_else(|| session.model.clone()),
            None => self.code_form.model.clone(),
        }
    }

    /// The usage gauge's figures for the composer's plan: the share used of its 5-hour limit, whether little is left,
    /// its number and its hover. None when the composer has no plan to read.
    pub(super) fn usage_parts(&self) -> Option<UsageParts> {
        use nexus_workbench::allowance::{self, LOW_ALLOWANCE, Source};
        let (source, read, _) = self.composer_plan()?;
        let now = crate::code::now_ms();
        let model = self.composer_model();
        let shown = match read {
            PlanRead::Read(plan) => five_hour(plan, model.as_deref(), now),
            _ => None,
        };
        let tightest = match read {
            PlanRead::Read(plan) => allowance::limiting_for(plan, model.as_deref(), now),
            _ => None,
        };
        let low = tightest.is_some_and(|tightest| tightest.left <= LOW_ALLOWANCE);
        let hint = if source == Source::Nexus {
            "Nexus Gateway usage for the selected organization. Provider plan allowances are separate.".to_string()
        } else {
            usage_hint(source, read, now)
        };
        // Low, the number says when it comes back: `92% · 41 min`.
        let text = shown.map(|shown| match shown.limit.resets_at {
            Some(at) if low => format!("{}% · {}", shown.used(), allowance::resets_in(at, now)),
            _ => format!("{}%", shown.used()),
        });
        Some(UsageParts {
            used: shown.map(|shown| shown.used()),
            low,
            text,
            hint,
        })
    }

    /// The usage warning the composer shows now, if any, and who pays. None when it is not low, the session's
    /// usage-limit stop already says so, or the person dismissed it (`usage_warning.rs`).
    fn usage_warning(
        &self,
        now: i64,
    ) -> Option<(
        nexus_workbench::allowance::Source,
        nexus_workbench::allowance::Allowance<'_>,
    )> {
        use nexus_workbench::allowance::{self, Reading};
        let (source, Reading::Read(Some(remaining)), limited) = self.composer_allowance()? else {
            return None;
        };
        (allowance::warns(Some(&remaining), limited) && !self.plan_probe.warnings.hides(source, &remaining, now))
            .then_some((source, remaining))
    }

    /// Hide the warning on screen until its limit resets.
    fn dismiss_usage_warning(&mut self, cx: &mut Context<Self>) {
        let now = crate::code::now_ms();
        let Some(dismissal) = self
            .usage_warning(now)
            .map(|(source, remaining)| nexus_workbench::allowance::Dismissal::of(source, &remaining))
        else {
            return;
        };
        self.plan_probe.warnings.dismiss(dismissal, now);
        cx.notify();
    }

    /// The usage warning over the composer, on Home and in a session's dock, with Dismiss and View usage.
    pub(super) fn render_usage_warning(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        use super::code_dock::action_button;
        use nexus_workbench::allowance;
        let now = crate::code::now_ms();
        let (source, remaining) = self.usage_warning(now)?;
        Some(
            h_flex()
                .w_full()
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(palette.border)
                .bg(palette.raised)
                .text_size(px(12.))
                .child(Icon::new(Lucide::CircleAlert).size(px(15.)))
                .child(
                    v_flex().flex_1().child(allowance::warning(source, &remaining)).child(
                        div()
                            .text_color(palette.muted)
                            .child(allowance::reset_text(&remaining, now, &chrono::Local)),
                    ),
                )
                .child(
                    action_button("plan-dismiss-usage", None, "Dismiss", false, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_usage_warning(cx))),
                )
                .child(
                    action_button("plan-view-usage", None, "View usage", false, palette).on_click(cx.listener(
                        |this, _, window, cx| this.open_native(crate::pages::PageId::Subscriptions, window, cx),
                    )),
                )
                .into_any_element(),
        )
    }

    /// The session the form describes, with its first message.
    pub(super) fn new_session(
        &self,
        project_id: String,
        text: String,
        attachments: crate::attachments::Draft,
    ) -> NewSession {
        let form = &self.code_form;
        let git = self
            .projects
            .iter()
            .any(|project| project.id == project_id && project.branch.is_some());
        // On another session's machine it never works in that session's checkout.
        let shared = self
            .projects
            .iter()
            .any(|project| project.id == project_id && run_place::on_cloud_machine(self, project));
        // No commit yet: nothing to start a worktree from, so the session works in the project folder.
        let worktree = (form.worktree && !form.base.no_commits(&project_id)) || shared;
        let base = form
            .base
            .for_project(&project_id)
            .filter(|_| worktree && !form.review.on);
        NewSession {
            base,
            project_id,
            agent: form.agent,
            model: form
                .selected_server_model()
                .map(str::to_owned)
                .or_else(|| self.opencode_model(form.agent, form.model.clone())),
            permission_mode: form.mode.as_str().to_string(),
            effort: form
                .effort
                .filter(|_| self.opencode_model(form.agent, form.model.clone()) == form.model),
            via: form.effective_via(),
            provider: form.provider.clone(),
            worktree: (worktree || form.review.on) && git,
            review: form.review.number.filter(|_| form.review.on && git),
            text,
            attachments,
        }
    }

    /// The "+" of a Gateway group (`gateway_groups.rs`): a session in the project's own copy that answers (`ready`), in
    /// the cloud when the project is Cloud ready (`cloud_default.rs`). With no copy of its own here and no checked
    /// setup, the set-up dialog clones every repository into a folder for it (`project_clone_here.rs`).
    pub(super) fn open_new_in_gateway(
        &mut self,
        lead: &crate::code::CodeProject,
        ready: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A copy on another session's cloud machine is that session's: a new one gets a machine of its own.
        let (shared, ready): (Vec<String>, Vec<String>) = ready.into_iter().partition(|id| {
            self.projects
                .iter()
                .any(|project| &project.id == id && run_place::on_cloud_machine(self, project))
        });
        if let Some(project) = ready.into_iter().next() {
            self.open_new_code_in(project, window, cx);
            return;
        }
        let in_project = super::gateway_groups::gateway_id(&lead.id)
            .and_then(|id| self.gateway_view(cx)?.in_project(None, Some(id)));
        if let Some(project) = in_project {
            self.open_in_gateway_project(project, !shared.is_empty(), window, cx);
            return;
        }
        let Some(repo) = lead.remotes.first().and_then(|remote| crate::links::repo_ref(remote)) else {
            return;
        };
        self.open_new_code(window, cx);
        // A session on the project's repository has a project, whatever the last New session had.
        self.leave_plain();
        self.cloud_ui.on = true;
        self.cloud_ui.repo = Some(crate::cloud::CloudRepo {
            name: repo.path.clone(),
            url: format!("https://{}/{}", repo.host, repo.path),
            private: false,
            pushed_at: None,
        });
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// A new session in Gateway project `project`, with no copy of it to open: in the cloud when the project is Cloud
    /// ready or `cloud` asks for it, else its set-up dialog opens.
    pub(super) fn open_in_gateway_project(
        &mut self,
        project: super::cloud_default::InProject,
        cloud: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_new_code(window, cx);
        self.code_form.project = None;
        // The session is the project's: not the last New session's No project, nor the repository it had on Cloud.
        // The project's own default applies afresh, as "Cloud by default for this project" does.
        self.leave_plain();
        self.leave_cloud(cx);
        self.cloud_ui.missing = None;
        let (id, name) = (project.id.clone(), project.name.clone());
        let repo = project.repo.clone().filter(|_| cloud);
        self.enter_project(Some(project), window, cx);
        if !self.cloud_ui.on && repo.is_some() {
            self.cloud_ui.repo = repo;
            // The project's own default, read again later, does not move it back to a computer with no copy.
            self.cloud_ui.run_picked = true;
            self.pick_cloud(window, cx);
        } else if !self.cloud_ui.on {
            let summary = self
                .org_scope
                .projects_mode
                .read(cx)
                .gateway_projects()
                .and_then(|listed| listed.projects.iter().find(|project| project.id == id).cloned());
            if let Some(summary) = summary {
                super::project_clone_here::CloneHere::open(self, &summary, name, true, window, cx);
            }
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// A new session in `project_id`, from its "+" in the sidebar or the project menu. A project on another session's
    /// cloud machine opens on a cloud machine of its own: only "Running machines" shares that one.
    pub(super) fn open_new_code_in(&mut self, project_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let shared = self
            .projects
            .iter()
            .find(|project| project.id == project_id && run_place::on_cloud_machine(self, project))
            .map(super::repo_groups::cloud_repo_of);
        match shared {
            None => self.open_new_code_at(project_id, window, cx),
            Some(Some(repo)) => {
                self.open_new_code(window, cx);
                self.pick_github_repo(repo, window, cx);
            }
            Some(None) => {
                self.open_new_code(window, cx);
                self.leave_plain();
                self.code_form.project = None;
                self.cloud_ui.repo = None;
                self.pick_cloud(window, cx);
            }
        }
    }

    /// A new session in `project_id`, on the machine that has it.
    pub(super) fn open_new_code_at(&mut self, project_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let open = matches!(self.view, View::NewCode);
        self.open_new_code(window, cx);
        self.code_form.project = Some(project_id.clone());
        self.code_form.plain = false;
        if open {
            self.code_form.switch_project();
            // Leaving Cloud: an agent that runs only there gives way, as "Run on this computer" does.
            self.leave_cloud(cx);
        } else {
            self.code_form.use_project();
        }
        self.read_bases(cx);
        self.cloud_ui.on = false;
        self.check_claude_trust(cx);
        self.cloud_ui.missing = None;
        // Another session's machine is a pick for this session alone.
        if !run_place::shares_machine(self) {
            self.code_form.remember();
        }
        self.overlay.close_launch_menu();
        // A folder here in a Gateway project runs where the project's default says (`cloud_default.rs`). A copy on a
        // server stays there.
        let here = self
            .projects
            .iter()
            .any(|project| project.id == project_id && project.machine.is_none());
        let in_project = here
            .then(|| self.gateway_view(cx)?.in_project(Some(&project_id), None))
            .flatten();
        self.enter_project(in_project, window, cx);
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Local has a scope immediately. A signed-in workspace needs its account before it can accept a project.
    pub(super) fn project_scope_ready(&self, cx: &App) -> bool {
        self.is_local() || (self.org_scope.account(cx).is_some() && self.account_gateway().is_some())
    }

    pub(super) fn show_project_add_failure(&mut self, reason: &str, cx: &mut Context<Self>) {
        self.show_notice(
            format!("Add a project: {reason}"),
            None,
            std::time::Duration::from_secs(8),
            cx,
        );
    }

    pub(super) fn project_add_refused(&mut self, reason: &str, cx: &mut Context<Self>) {
        eprintln!("nexus-desktop-gpui: Add a project: {reason}");
        self.show_project_add_failure(reason, cx);
    }

    /// Pick a folder with the system's picker and add it as a project; a new session in it opens once it is added.
    pub(super) fn add_project(&mut self, cx: &mut Context<Self>) {
        self.overlay.close_launch_menu();
        if !self.project_scope_ready(cx) {
            self.project_add_refused("Wait for the workspace to open before adding a folder.", cx);
            return;
        }
        if self.is_local()
            && let Some((reason, _)) = self.local_code_blocker()
        {
            self.project_add_refused(reason, cx);
            return;
        }
        let Some(runner) = &self.runner else {
            self.refuse_read_only(cx);
            cx.notify();
            return;
        };
        let scope = self.code_scope.clone();
        let guard = runner.source_guard();
        let picked = super::project_dialog::pick_project_folder(cx);
        cx.spawn(async move |this, cx| {
            let picked = match picked.await {
                Ok(None) => return,
                Ok(Some(path)) => Ok(path),
                Err(error) => Err(error),
            };
            if this
                .update(cx, |this, cx| {
                    let error = match picked {
                        Err(error) => error.into(),
                        Ok(_) if !this.project_scope_ready(cx) || this.code_scope != scope || !guard() => {
                            "The active workspace changed while the folder picker was open. Choose the folder again."
                                .into()
                        }
                        Ok(path) => {
                            if this.is_local()
                                && let Some((reason, _)) = this.local_code_blocker()
                            {
                                reason.into()
                            } else if let Some(runner) = &this.runner {
                                runner.add_project(path, Some(cx.entity_id()));
                                return;
                            } else {
                                this.read_only_note()
                            }
                        }
                    };
                    this.project_add_refused(&error, cx);
                })
                .is_err()
            {
                eprintln!("nexus-desktop-gpui: Add a project: The workspace closed while the folder picker was open.");
            }
        })
        .detach();
    }

    pub(super) fn toggle_launch_menu(&mut self, menu: LaunchMenu, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.launch_menu() == Some(menu) {
            self.overlay.close_launch_menu();
        } else {
            self.open_overlay(Overlay::LaunchMenu(menu));
        }
        if self.overlay.launch_menu() == Some(LaunchMenu::Model) {
            self.refresh_harness(cx);
        }
        // The section menu opens on its checked section, however far down a long list it is.
        if self.overlay.launch_menu() == Some(LaunchMenu::Section) {
            let sections = self.groups.groups.sections();
            let current = super::section_pick::picked(sections, self.groups.section_pending.as_deref());
            let current = current.map(|section| section.id.as_str());
            super::section_pick::open_on(&self.groups.section_scroll, sections, current);
        }
        // "Runs on" says when cloud machines are unavailable before Cloud is picked: their availability is read again.
        if self.overlay.launch_menu() == Some(LaunchMenu::Machine) && crate::cloud::get().is_some() {
            self.load_cloud_account(window, cx);
        }
        if self.overlay.launch_menu() == Some(LaunchMenu::Workspace)
            && run_place::workspace_picks(self).0 == WorkspacePick::Worktree
        {
            // On another session's machine the worktree is not the person's pick, so nothing remembers it.
            if self.code_form.worktree {
                self.choose_worktree(window, cx);
            } else {
                self.read_bases(cx);
            }
        }
        if self.overlay.launch_menu() == Some(LaunchMenu::Project) {
            self.drop_idle_menu_clone(cx);
            self.drop_idle_menu_server_folder(cx);
            // A list that failed or had no GitHub sign-in is read again: GitHub may be connected since.
            if !self.is_local() && !matches!(self.github_picks(), Some(Ok(_))) {
                self.load_cloud_repos(window, cx);
            }
            // Each opening starts with an empty search, focused, and the first row lit. `set_value` sends no change
            // event, so the stored query is cleared with the box (`clear_search`).
            self.cloud_ui.cursor = 0;
            self.cloud_ui.scope = Default::default();
            self.cloud_ui.github_all = false;
            let search = self.repo_search().clone();
            super::picker_navigation::clear_search(&mut self.cloud_ui.query, &search, window, cx);
            self.cloud_ui.list_scroll.scroll_to_item(0);
        }
        if self.overlay.launch_menu() == Some(LaunchMenu::Model) {
            // The model menu shares the chat model menu's search: empty, focused, and the cursor on the picked row.
            self.load_local_provider_choices(cx);
            self.prepare_model_search(window, cx);
        } else if self.overlay.launch_menu().is_none() && menu == LaunchMenu::Model {
            self.focus_composer(window, cx);
        }
        cx.notify();
    }

    pub(super) fn load_local_provider_choices(&mut self, cx: &mut Context<Self>) {
        if !self.is_local() || !self.local_mode.opt_in.enabled() {
            self.code_form.providers.clear();
            return;
        }
        let read = crate::pages::local_providers::read_for_picker(cx);
        self.code_form.provider_load = Some(cx.spawn(async move |this, cx| {
            let choices = read.await.map(|settings| {
                nexus_workbench::provider::ProviderSet::from_settings(&settings, &Default::default(), None, true)
                    .iter()
                    .map(|provider| LocalProviderChoice {
                        id: provider.id().clone(),
                        name: provider.name(),
                        agents: provider.agents(),
                        server_models: settings
                            .servers
                            .iter()
                            .find(|server| &server.id == provider.id())
                            .map(|server| server.models.clone()),
                    })
                    .collect::<Vec<_>>()
            });
            if let Err(error) = this.update(cx, |this, cx| {
                if this.is_local() {
                    match choices {
                        Ok(choices) => this.code_form.update_provider_choices(choices),
                        Err(error) if this.code_form.provider.is_some() || this.code_form.provider_loading() => {
                            this.code_form.require_provider_reselection(error);
                        }
                        Err(error) => eprintln!("nexus-desktop-gpui: local provider picker: {error}"),
                    }
                    cx.notify();
                }
            }) {
                eprintln!("nexus-desktop-gpui: local provider picker closed: {error}");
            }
        }));
    }

    pub(super) fn close_launch_menu(&mut self, cx: &mut Context<Self>) {
        if self.overlay.close_launch_menu().is_some() {
            cx.notify();
        }
    }

    /// A menu's box that a click outside closes.
    pub(super) fn launch_box(
        &self,
        id: &'static str,
        width: f32,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        menu_box(id, width, palette)
            // Over the art, the menu is frosted glass: the art blurred under a tint of the menu's color.
            .when(self.frosted(cx), |menu| {
                menu.relative().bg(transparent_black()).child(super::backdrop::frost(
                    crate::tokens::radius::CARD,
                    palette.solid().menu.opacity(0.8),
                    None,
                ))
            })
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| this.close_launch_menu(cx)))
    }

    /// The launch head (`wb-new-title`): the Nexus AI mark, then the question, centred over the composer.
    /// The same with or without a project, as the Nexus app's `new-session.tsx` and the web's home.
    pub(super) fn render_launch_head(&self, palette: Palette) -> impl IntoElement {
        v_flex()
            .w_full()
            .items_center()
            .child(maker_mark("nexus", 32., palette))
            .child(
                div()
                    .mt(px(8.))
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(palette.foreground)
                    .text_center()
                    .child("What should we build?"),
            )
    }

    /// The where line under the classic composer's box (Settings › Appearance › Minimal composer off), full width. None
    /// for the minimal composer, whose strip holds it (`composer_strip.rs`).
    pub(super) fn classic_where_line(&self, plain: bool, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        (!crate::paths::minimal_composer()).then(|| {
            div()
                .w_full()
                .px(px(4.))
                .child(self.render_where_line(plain, false, palette, cx))
        })
    }

    /// The where line's project chip. A chat started in a plain project names it. A session Gateway starts from a
    /// project (`CloudUi::project_start`) names that project, not the repository it opens on. Another cloud session
    /// names its repository (`RepoChip`), as does a repository with no copy here; else the folder picked.
    pub(super) fn where_project_label(&self, plain: bool, cx: &App) -> SharedString {
        if plain {
            let named = match &self.groups.pending {
                Some(crate::project_groups::Home::Plain(id)) => {
                    self.groups.groups.projects.iter().find(|project| &project.id == id)
                }
                _ => None,
            };
            return named.map_or_else(|| "No project".into(), |project| project.name.clone().into());
        }
        if let Some(project) = self.project_start(cx) {
            return project.name.into();
        }
        let repo = if self.cloud_ui.on {
            self.cloud_ui.repo.as_ref()
        } else {
            self.cloud_ui.missing_repo(cx)
        };
        if let Some(repo) = repo {
            return repo.name.clone().into();
        }
        if self.cloud_ui.on {
            return "Pick a repository".into();
        }
        self.code_form
            .project
            .as_ref()
            .and_then(|id| self.projects.iter().find(|project| &project.id == id))
            .map_or_else(|| "Pick a project".into(), |project| project.name.clone().into())
    }

    /// The where line under the composer: the project, where it runs and the workspace. Who pays is in the model
    /// panel. Each chip opens its menu 8px under it. `plain`: no project, so the row reads "No project", "No branch" and
    /// the machine. `in_strip`: the line shares the strip with the launch chips, so a crowded strip drops the machine's
    /// name before the project and section truncate (`where_fit.rs`).
    pub(super) fn render_where_line(
        &self,
        plain: bool,
        in_strip: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let form = &self.code_form;
        let project = run_place::start_project(self).filter(|_| !plain);
        let frosted = self.frosted(cx);
        let cloud_repo = (!plain && self.cloud_ui.on)
            .then_some(self.cloud_ui.repo.as_ref())
            .flatten();
        let missing = (!plain && !self.cloud_ui.on)
            .then(|| self.cloud_ui.missing_repo(cx).cloned())
            .flatten();
        let project_label = self.where_project_label(plain, cx);
        // With Settings › Appearance › Section in New session on, a session with a repository picks its section; one
        // with none goes where it always went (`section_pick.rs`). Off, a section's "+" still files it there.
        let has_repository = if self.cloud_ui.on {
            cloud_repo.is_some()
        } else {
            project.is_some() || missing.is_some()
        };
        // In the strip, the room decides which names go: the machine's, then the section's, then the project truncates
        // (`where_fit.rs`). Elsewhere, and once the strip stacks its halves, the box's width does
        // (`composer_strip::StripTier`).
        let tier = self.composer.state(cx).layout.strip;
        let fit = self.composer.state(cx).where_fit.clone();
        let fitted = in_strip && !tier.two_rows;
        let (section_icon, machine_icon_only) = if fitted {
            (fit.step().section_icon(), fit.step().machine_icon())
        } else {
            (tier.where_icons, tier.where_icons)
        };
        let shows_section = crate::paths::new_session_section() && super::section_pick::shows(plain, has_repository);
        let section_name: Option<SharedString> = (fitted && shows_section).then(|| {
            super::section_pick::chip_label(self.groups.groups.sections(), self.groups.section_pending.as_deref())
                .into()
        });
        let project = project.filter(|_| missing.is_none());
        let (workspace_pick, _) = run_place::workspace_picks(self);
        let git = project.is_some_and(|project| project.branch.is_some());
        let cloud = self.cloud_ui.on;
        let workspace = (git && !cloud).then(|| {
            let host = self.review_host();
            let label: String = match (form.review.on, form.review.number) {
                (true, Some(number)) => format!("Review {}", host.reference(number)),
                (true, None) => "Review".into(),
                _ if workspace_pick == WorkspacePick::Worktree => self.worktree_label(),
                _ => "Project folder".into(),
            };
            let icon = if form.review.on {
                Lucide::GitPullRequest
            } else if workspace_pick == WorkspacePick::Worktree {
                Lucide::GitBranch
            } else {
                Lucide::Folder
            };
            (icon, SharedString::from(label))
        });
        let place = run_place::place(self, cx);
        // The project's cloud default, as its own (`cloud_default.rs`).
        let default_label = (!plain && cloud).then(|| self.default_chip(cx)).flatten();
        let machine = default_label.clone().unwrap_or_else(|| place.name());
        let shows_machine = self.account_gateway().is_some();
        let control_reason = self.account_control_reason();
        let measure = fitted.then(|| {
            let machine_names: Vec<(SharedString, bool)> = shows_machine
                .then(|| (machine.clone(), true))
                .into_iter()
                .chain(control_reason.map(|_| (crate::code::THIS_COMPUTER.into(), false)))
                .collect();
            fit.measure_names(machine_names, section_name).into_any_element()
        });
        let look = WhereLook {
            plain,
            project: project_label,
            short_project: tier.short_project,
            section: shows_section.then_some(section_icon),
            machine: shows_machine.then_some(place),
            default_label,
            machine_icon_only,
            control_reason,
            workspace,
            measure,
            frosted,
        };
        render_where_line(self, look, palette, cx)
    }

    /// "Runs on" (`MachinePicker`, `nexus_desktop_new_session::machine_menu`): what it shows, read from the window.
    fn machine_menu(&self, cx: &mut Context<Self>) -> MachineMenu {
        MachineMenu {
            place: run_place::place(self, cx),
            // The project's default row is checked instead of Cloud while the session follows it.
            following: !self.new_plain() && self.default_chip(cx).is_some(),
            servers: run_place::server_rows(self, cx),
            running: run_place::running_rows(self, cx),
            cloud_closed: cloud_closed(self.cloud_ui.account.as_ref()),
        }
    }

    /// "Runs on" with the project's own choice (`projects_mode.rs`, `cloud_default.rs`) after Cloud.
    fn render_machine_menu(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let menu = self.machine_menu(cx);
        let default_row = (!self.new_plain())
            .then(|| {
                let row = self.default_row(cx);
                super::projects_mode::cloud_default_row(self.project_cloud(cx), row, palette)
            })
            .flatten();
        render_machine_menu(self, &menu, default_row, palette, cx)
    }

    /// Run the new session on this computer (None) or on server `server`: its latest project, as a server's + does.
    pub(super) fn run_on(&mut self, server: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        // The picked project's copy there goes first, and leaving another session's machine keeps its repository.
        let picked = run_place::picked_repo(self, cx).map(|(key, _)| key);
        let shared = run_place::start_project(self)
            .filter(|project| run_place::on_cloud_machine(self, project))
            .and_then(super::repo_groups::cloud_repo_of);
        self.leave_plain();
        self.overlay.close_launch_menu();
        // The repository picked stays picked: its copy there, else the offer to clone it there or run it in the cloud.
        let wanted = self
            .cloud_ui
            .on
            .then(|| self.cloud_ui.repo.clone())
            .flatten()
            .or_else(|| self.cloud_ui.take_missing_repo(cx))
            .or(shared);
        self.cloud_ui.on = false;
        self.cloud_ui.missing = None;
        if let Some(repo) = wanted {
            let key = super::repo_groups::cloud_repo_key(&repo);
            // The Gateway project's own copy there first: a folder with all its repositories has no remote to match.
            let copy = self.own_copy_on(server, key.as_deref(), cx).or_else(|| {
                self.projects
                    .iter()
                    .find(|project| {
                        project.machine.as_deref() == server && super::repo_groups::repo_key(&project.remotes) == key
                    })
                    .map(|project| project.id.clone())
            });
            match (copy, server) {
                (Some(copy), _) => return self.open_new_code_in(copy, window, cx),
                (None, _) => {
                    self.code_form.project = None;
                    self.set_missing(Some(repo), server.map(String::from), window, cx);
                    cx.notify();
                    return;
                }
            }
        }
        let there = || {
            self.projects
                .iter()
                .filter(|project| project.machine.as_deref() == server && !project.empty_workspace)
        };
        let project = self.own_copy_on(server, None, cx).or_else(|| {
            there()
                .find(|project| picked.is_some() && super::repo_groups::repo_key(&project.remotes) == picked)
                .or_else(|| there().next())
                .map(|project| project.id.clone())
        });
        match (project, server) {
            (Some(project), _) => self.open_new_code_in(project, window, cx),
            // A server with no project yet: the project menu offers a folder there, or a clone (`ProjectPicker`).
            (None, Some(server)) => {
                self.drop_idle_menu_clone(cx);
                self.drop_idle_menu_server_folder(cx);
                self.open_overlay(Overlay::LaunchMenu(LaunchMenu::Project));
                self.open_server_folder_in_menu(server, false, window, cx);
            }
            (None, None) => self.code_form.project = None,
        }
        cx.notify();
    }

    /// The copy on `server` (None: this computer) of the Gateway project the new session is in, for repository `key`
    /// (None: any of its repositories): the folder the person put in the project or the machine started for it
    /// (`GatewayGroups::own_copy`). A folder that holds every repository of the project is no git checkout and has no
    /// remote, so matching remotes never finds it.
    pub(super) fn own_copy_on(&self, server: Option<&str>, key: Option<&str>, cx: &App) -> Option<String> {
        let project = self.cloud_ui.project.as_ref()?;
        if key.is_some_and(|key| !project.keys.iter().any(|own| own == key)) {
            return None;
        }
        let view = self.gateway_view(cx)?;
        self.projects
            .iter()
            .filter(|copy| copy.machine.as_deref() == server && !copy.empty_workspace)
            .find(|copy| view.own_copy(copy, &project.id))
            .map(|copy| copy.id.clone())
    }

    /// Run the new session on another session's cloud machine, in a worktree of its own there.
    fn run_on_running(&mut self, machine: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_launch_menu();
        let Some(project) = run_place::checkout_on(self, machine, cx).map(|project| project.id.clone()) else {
            return;
        };
        self.groups.pending = None;
        self.open_new_code_at(project, window, cx);
    }

    /// A project or a server picked: the session has a project again, and the next New session opens so too
    /// (`rememberPlace`).
    pub(super) fn leave_plain(&mut self) {
        if !self.code_form.plain {
            return;
        }
        self.code_form.plain = false;
        self.groups.pending = None;
        self.code_form.remember();
    }

    /// A pick of the person's own project (a sidebar group with no repository): a session with no project, filed there.
    pub(super) fn pick_own_project(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_launch_menu();
        self.code_form.plain = true;
        self.code_form.remember();
        self.new_chat_in(id, window, cx);
        cx.notify();
    }

    /// A pick of a repository's project (`ids`, its copies): in the cloud while Cloud is picked, else its copy where
    /// the session runs, else any copy on this computer or a server, else the cloud, where it already runs.
    pub(super) fn pick_repo_project(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_plain();
        let members: Vec<&crate::code::CodeProject> = ids
            .iter()
            .filter_map(|id| self.projects.iter().find(|project| &project.id == id))
            .collect();
        let repo = members
            .iter()
            .find_map(|project| super::repo_groups::cloud_repo_of(project));
        let in_cloud = |project: &&crate::code::CodeProject| run_place::on_cloud_machine(self, project);
        if self.cloud_ui.on
            && let Some(repo) = repo.clone()
        {
            self.pick_repo(repo, window, cx);
            return;
        }
        let here = (!self.cloud_ui.on)
            .then(|| {
                self.code_form
                    .project
                    .as_deref()
                    .and_then(|id| self.projects.iter().find(|project| project.id == id))
                    .map(|project| project.machine.clone())
            })
            .flatten()
            .unwrap_or(None);
        let copy = members
            .iter()
            .find(|project| !in_cloud(project) && project.machine == here)
            .or_else(|| members.iter().find(|project| !in_cloud(project)))
            .map(|project| project.id.clone());
        match (copy, repo) {
            (Some(copy), _) => self.open_new_code_in(copy, window, cx),
            (None, Some(repo)) => self.pick_github_repo(repo, window, cx),
            (None, None) => {
                if let Some(first) = ids.first() {
                    self.open_new_code_in(first.clone(), window, cx);
                }
            }
        }
    }

    /// A pick from GitHub runs in the cloud, so nothing downloads to this computer. Its project shows in the sidebar
    /// with the session; Clone to this computer stays one click away on the machine menu.
    pub(super) fn pick_github_repo(
        &mut self,
        repo: crate::cloud::CloudRepo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_plain();
        self.pick_cloud(window, cx);
        self.cloud_ui.missing = None;
        // Picking it closes the project menu `pick_cloud` opened while no repository was picked.
        self.pick_repo(repo, window, cx);
    }

    /// The project menu's end, for the chosen machine (`ProjectPicker`): on this computer Open a folder (a repository
    /// comes from GitHub above, or from Clone to this computer); on a server, a folder there and, when its host clones,
    /// Clone a repository there. A form picked here opens in the menu. Answers whether a form is open, for the menu's
    /// width.
    pub(super) fn render_project_menu_add(
        &self,
        plain: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> (AnyElement, bool) {
        let picked_machine = (!plain)
            .then(|| self.code_form.project.as_deref())
            .flatten()
            .and_then(|id| self.projects.iter().find(|project| project.id == id))
            .and_then(|project| project.machine.clone());
        let server = self
            .server_folder_in_menu(cx)
            .map(str::to_string)
            .or(picked_machine)
            .and_then(|machine| self.servers.iter().find(|server| server.id == machine));
        if let Some(server) = server {
            if let Some(field) = self.server_folder_for(&server.id, true, cx) {
                return (field.into_any_element(), true);
            }
            // A repository reaches a server from GitHub's list: picked, then cloned there from the card it shows.
            let folder_id = server.id.clone();
            let menu = v_flex().child(
                pick_row(
                    "launch-server-folder",
                    Lucide::FolderOpen,
                    format!("Add a folder on {}…", server.name).into(),
                    None,
                    Badge::None,
                    false,
                    palette,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_server_folder_in_menu(&folder_id, false, window, cx)
                })),
            );
            return (menu.into_any_element(), false);
        }
        if let Some(form) = self.menu_clone(cx) {
            return (form.into_any_element(), true);
        }
        let menu = v_flex().child(
            pick_row(
                "launch-add-project",
                Lucide::FolderOpen,
                "Open a folder…".into(),
                Some("A folder on this computer".into()),
                Badge::None,
                false,
                palette,
            )
            .on_click(cx.listener(|this, _, _, cx| this.add_project(cx))),
        );
        (menu.into_any_element(), false)
    }

    /// The workspace chip's menu (`nexus_desktop_new_session::workspace_menu`), with the open pick's list.
    fn render_workspace_menu(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let picks = run_place::workspace_picks(self);
        let list = match picks.0 {
            WorkspacePick::Review => Some(self.render_review_list(palette, cx).into_any_element()),
            WorkspacePick::Worktree => Some(self.render_base_list(palette, cx).into_any_element()),
            WorkspacePick::ProjectFolder => None,
        };
        let request = self.review_host().request();
        render_workspace_menu(self, picks, request, list, palette, cx)
    }

    /// The model chip's words: the model the new session launches on, else the one Default runs ("Opus 5.5"),
    /// else the agent while its models are read.
    pub(super) fn launch_chip_model(&self) -> String {
        let form = &self.code_form;
        if let Some(model) = form.selected_server_model() {
            return model.to_string();
        }
        if form.server_models().is_some() {
            return "Choose a server model".into();
        }
        let models = self.agent_catalog(form.agent);
        match &self.form_launch_model() {
            Some(id) if id == super::code_picker::AUTO => super::auto_route_preview::chip_text(
                form.auto_any.then_some(form.agent),
                self.auto_route.model(form.effective_via()),
            ),
            Some(id) => models
                .iter()
                .find(|model| &model.id == id)
                .map_or_else(|| id.clone(), |model| model.name.clone()),
            None => crate::code::default_model_name(&models).map_or_else(
                || label(form.agent).to_string(),
                |name| super::code_picker::default_label(Some(&name)),
            ),
        }
    }

    /// The toolbar's right chip on Home: the one model chip, "[agent] Opus 5.5 High", which opens the model panel.
    /// An agent that can't run here is a row under the models, in the panel's "not set up" fold.
    pub(super) fn render_launch_right(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let form = &self.code_form;
        if form.agent == SessionAgent::Acp {
            return div().into_any_element();
        }
        let tier = self.composer.state(cx).layout.strip;
        let model: SharedString = self.launch_chip_model().into();
        // The effort follows the model in the chip, quieter: not for a model without effort, nor in a narrow box, where
        // the model's name keeps the room. A mode other than the agent's default adds its shield.
        let efforts = if tier.effort { self.form_efforts() } else { Vec::new() };
        let mode_note = super::code_dock::mode_note(form.agent, mode_for_agent(form.agent, Some(form.mode)));
        let effort: SharedString = form.effort.map_or("Default", effort_name).into();
        let open = self.overlay.launch_menu();
        // The mark says what runs: the agent's (rule M1). Who pays is the gauge's mark, after this chip.
        let mark = maker_mark(harness_mark(form.agent), 14., palette).into_any_element();
        let effort_tip = if efforts.is_empty() {
            String::new()
        } else {
            format!(" · Effort {effort}")
        };
        let mode_tip = mode_note
            .as_ref()
            .map(|note| format!(" · {}", note.name))
            .unwrap_or_default();
        let tip = SharedString::from(format!("{} · {model}{effort_tip}{mode_tip}", label(form.agent)));
        // One chip, "[mark] Opus 5.5 High": the chip opens the model panel, which also holds the reasoning and the
        // permissions.
        let model_open = open == Some(LaunchMenu::Model);
        // The model keeps its name at every width (`composer_strip::StripTier`); a long one truncates.
        let model_chip = toolbar_chip("launch-model", model_open, false, palette)
            .min_w_0()
            .max_w(px(260.))
            .flex_shrink(1.)
            .when_some(super::session_hints::tip_while_closed(model_open, tip), |chip, tip| {
                chip.tip_status(tip)
            })
            .menu_trigger(
                model_open,
                cx,
                |this| this.overlay.launch_menu() == Some(LaunchMenu::Model),
                |this, window, cx| this.toggle_launch_menu(LaunchMenu::Model, window, cx),
            )
            .child(mark)
            .child(div().min_w_0().truncate().child(model))
            .when(!efforts.is_empty(), |chip| {
                chip.child(
                    div()
                        .flex_none()
                        .debug_selector(|| "launch-model-effort".into())
                        .text_color(palette.muted)
                        .child(effort.clone()),
                )
            })
            .when_some(mode_note, |chip, note| {
                chip.child(
                    Icon::new(note.icon)
                        .size(px(13.))
                        .flex_none()
                        .text_color(if note.risky { palette.destructive } else { palette.muted }),
                )
            });
        // Which model and how hard; who pays and what is left is the gauge after these (`gauge.rs`).
        h_flex()
            .h(px(28.))
            .min_w_0()
            .gap(px(4.))
            .child(div().relative().min_w_0().child(model_chip).when_some(
                motion::presence("launch-model-menu", model_open, cx),
                |frame, phase| {
                    let menu = self.render_launch_model_menu(palette, cx);
                    frame.child(menu_under_box(phase.menu("launch-model-menu", DROP, menu), true))
                },
            ))
            .into_any_element()
    }

    /// The agent's models, without its own "default" entry and the model it runs: the "Default" row is those.
    pub(super) fn agent_models(&self, agent: SessionAgent) -> Vec<nexus_workbench::agent_models::Model> {
        super::model_menu::listed_models(&self.agent_catalog(agent))
    }

    /// The agent's models in the picker here, its groups' sets joined: OpenCode lists both of its row sets on a new
    /// session (`opencode_rows::row_sets`), every other agent its one set.
    pub(super) fn agent_catalog(&self, agent: SessionAgent) -> Vec<nexus_workbench::agent_models::Model> {
        self.agent_groups(agent)
            .into_iter()
            .flat_map(|group| group.models)
            .collect()
    }

    /// The groups `agent` lists under the picker: one per source. OpenCode lists its own providers under Your plans and
    /// Gateway's catalog under Gateway, sharing no id (`opencode_rows::split_rows`); every other agent lists its one set
    /// under its source.
    fn agent_groups(&self, agent: SessionAgent) -> Vec<PickerGroup> {
        use super::code_picker::Source;
        if agent == SessionAgent::Nexus && self.nexus_session_agent().is_some() {
            let models = self.gateway_models();
            return vec![PickerGroup {
                default: default_name(&models),
                models,
                source: Source::Gateway,
            }];
        }
        if agent == SessionAgent::Opencode {
            match self.opencode_sets() {
                super::opencode_rows::RowSets::Both => {
                    // The Default row names the model OpenCode's own default runs, which a shared id does not move.
                    let own = self.reported_models(agent);
                    let default = default_name(&own);
                    let (own, gateway) = super::opencode_rows::split_rows(
                        own,
                        super::opencode_rows::gateway_models(&self.models),
                        self.opencode_route(agent),
                    );
                    return vec![
                        PickerGroup {
                            source: Source::of(agent),
                            default,
                            models: own,
                        },
                        PickerGroup {
                            source: Source::Gateway,
                            default: None,
                            models: gateway,
                        },
                    ];
                }
                super::opencode_rows::RowSets::Route if self.opencode_on_gateway(agent) => {
                    let models = super::opencode_rows::gateway_models(&self.models);
                    return vec![PickerGroup {
                        default: default_name(&models),
                        models,
                        source: Source::of(agent),
                    }];
                }
                super::opencode_rows::RowSets::Route => {}
            }
        }
        let models = self.reported_models(agent);
        vec![PickerGroup {
            default: default_name(&models),
            models,
            source: Source::of(agent),
        }]
    }

    /// The models the agent reported, as it lists them on its own providers.
    pub(super) fn reported_models(&self, agent: SessionAgent) -> Vec<nexus_workbench::agent_models::Model> {
        let info = if matches!(self.view, View::Code(_)) {
            self.picker_harness_info(agent)
        } else {
            self.launch_harness_info(agent)
        };
        info.and_then(|info| info.models.clone()).unwrap_or_default()
    }

    /// A remembered or session model as the picker lists it: an alias the list leaves out because it runs what
    /// "Default" runs (`opus` beside Opus 5.5) is the "Default" row, so that row shows as picked.
    pub(super) fn listed_pick(&self, agent: SessionAgent, model: Option<&str>) -> Option<String> {
        listed_pick_in(&self.agent_catalog(agent), model)
    }

    /// Whether an agent can be picked: unknown until the agents are read, then only an installed one.
    pub(super) fn agent_installed(&self, agent: SessionAgent) -> bool {
        self.launch_harness_info(agent)
            .map_or_else(|| self.harness_machine().is_none(), |info| info.path.is_some())
    }

    /// The open Code session the model menu picks for, when its chip opened the menu: its agent and model. A session
    /// can switch between Claude Code and Codex after the person confirms its context handoff.
    pub(super) fn session_pick(&self) -> Option<(SessionAgent, Option<String>)> {
        match &self.view {
            View::Code(view) if view.dock.menu == Some(super::code_dock::Menu::Model) => self
                .code_session()
                .map(|session| (session.agent, session.picker_values().model)),
            // An open Gateway chat keeps the Nexus agent; its model is the next message's.
            View::Chat => Some((SessionAgent::Nexus, self.model.as_ref().map(|model| model.id.clone()))),
            _ => None,
        }
    }

    fn launch_picker_ready(&self) -> bool {
        if self.chat_picker() {
            return true;
        }
        (!matches!(self.view, View::Code(_)) || self.session_pick().is_some())
            && !self.picker_harness_waiting()
            && self.picker_harness_error().is_none()
    }

    fn picker_agent_installed(&self, agent: SessionAgent) -> bool {
        if self.cloud_ui.on && matches!(self.view, View::NewCode) {
            return super::harness::offers_agent_on(agent, true);
        }
        self.picker_harness_info(agent).is_some_and(|info| info.path.is_some())
    }

    fn launch_picker_catalog(&self) -> Vec<super::code_picker::Catalog<SessionAgent>> {
        if self.chat_picker() {
            return self.chat_picker_catalog();
        }
        let session_pick = self.session_pick();
        let remote = match session_pick {
            Some(_) => self.picker_machine().is_some(),
            None => self.cloud_ui.on || self.picker_machine().is_some(),
        };
        let mut catalogs = SessionAgent::ALL
            .into_iter()
            // A session lists its own agent and those it can switch to; the switch refuses any other. Its own agent
            // stays whatever `offers_agent_on` says for the target machine.
            .filter(|agent| {
                session_pick.as_ref().is_some_and(|(current, _)| current == agent) || self.lists_agent_here(*agent)
            })
            .filter(|agent| match session_pick {
                Some((current, _)) if *agent == current => true,
                Some((current, _)) => {
                    nexus_workbench::agent_switch::can_switch(current, *agent)
                        && super::harness::offers_agent_on(*agent, remote)
                }
                None => super::harness::offers_agent_on(*agent, remote),
            })
            .flat_map(|agent| self.picker_catalogs(agent))
            .collect::<Vec<_>>();
        super::code_picker::order_by_source(&mut catalogs);
        catalogs
    }

    /// Whether the panel lists `agent` on this computer: always, except in local mode, which lists an agent with a plan
    /// or a provider for it.
    fn lists_agent_here(&self, agent: SessionAgent) -> bool {
        !self.is_local()
            || local_plan_agent(agent)
            || self
                .code_form
                .providers
                .iter()
                .any(|choice| choice.agents.contains(&agent))
    }

    /// The agents an open session's panel would list if it could switch to any of them: listed here, offered on the
    /// session's machine, and installed. The ones it can't switch to show dim, with the reason.
    fn session_offered_agents(&self) -> Vec<SessionAgent> {
        let remote = self.picker_machine().is_some();
        SessionAgent::ALL
            .into_iter()
            .filter(|agent| {
                self.lists_agent_here(*agent)
                    && super::harness::offers_agent_on(*agent, remote)
                    && self.picker_agent_installed(*agent)
            })
            .collect()
    }

    /// The catalogs `agent` lists under the picker, one per group.
    fn picker_catalogs(&self, agent: SessionAgent) -> Vec<super::code_picker::Catalog<SessionAgent>> {
        use super::code_picker::{Catalog, Model, with_auto};
        use crate::agents::modes::takes_auto;
        let installed = self.picker_agent_installed(agent);
        let auto = self.session_pick().is_none() && self.account_gateway().is_some() && takes_auto(agent);
        self.agent_groups(agent)
            .into_iter()
            .map(|group| {
                let models: Vec<Model> = super::model_menu::listed_models(&group.models)
                    .into_iter()
                    .map(|model| Model {
                        id: model.id,
                        name: model.name,
                    })
                    .collect();
                Catalog {
                    agent,
                    source: group.source,
                    name: label(agent).to_string(),
                    installed,
                    default_name: group
                        .default
                        .map(|name| super::code_picker::distinguish_default(name, &models)),
                    models: with_auto(auto, models),
                }
            })
            .collect()
    }

    fn can_pick_launch_row(&self, row: &LaunchRow) -> bool {
        super::code_picker::can_pick(
            &self.launch_picker_catalog(),
            self.launch_picker_ready(),
            self.nexus_session_agent(),
            row,
        )
    }

    /// The open session's agent when it is Nexus's own (no coding agent): its picker lists only that agent's models.
    fn nexus_session_agent(&self) -> Option<SessionAgent> {
        self.session_pick()
            .map(|(agent, _)| agent)
            .filter(|agent| *agent == SessionAgent::Nexus)
    }

    /// The model panel's list, with the same readiness and catalog guards as selection, and how many of its rows are
    /// favorites (listed first, under their own heading).
    pub(super) fn launch_panel(&self, cx: &App) -> super::code_picker::Panel<SessionAgent> {
        super::code_picker::panel_rows(
            &self.launch_picker_catalog(),
            self.launch_picker_ready(),
            self.nexus_session_agent(),
            &self.code_form.favorites(),
            &self.composer.state(cx).picker.query,
            self.composer.state(cx).picker.browse,
        )
    }

    pub(super) fn launch_rows(&self, cx: &App) -> Vec<LaunchRow> {
        self.launch_panel(cx).rows
    }

    /// The model panel's list as it draws: its rows, the items that carry them, and what each row's name and check
    /// read. Read once for a frame, so a catalog of hundreds of models costs what the screen shows.
    pub(super) fn launch_list(&self, cx: &App) -> LaunchList {
        use super::code_picker::{PanelExtras, Source};
        let panel = self.launch_panel(cx);
        let session = self.session_pick();
        let plain = self.chat_picker();
        let picker = &self.composer.state(cx).picker;
        let query = picker.query.as_str();
        let searching = !query.trim().is_empty();
        // The calm panel lists the pinned models and "More models"; the agents that can't run here wait for browsing.
        let missing = self.missing_panel_rows(cx);
        // Gateway's models that can't be picked stay listed, dim, wherever the panel lists Gateway's catalog: a blocked
        // one with the organization's lock, one coming soon with that note.
        let blocked_harness = if plain {
            None
        } else {
            self.launch_picker_catalog()
                .into_iter()
                .find(|catalog| catalog.source == Source::Gateway || self.opencode_on_gateway(catalog.agent))
                .map(|catalog| catalog.agent)
        };
        let mut blocked = if !panel.calm && (plain || blocked_harness.is_some()) {
            super::blocked_models::unavailable_models(&self.models, query)
        } else {
            Vec::new()
        };
        // An open session lists the agents it can't switch to, dim, each with the reason.
        if let Some((current, _)) = session.as_ref().filter(|_| !plain && !panel.calm) {
            blocked.extend(super::blocked_models::unswitchable_agents(
                *current,
                &self.session_offered_agents(),
                query,
            ));
        }
        // A search that finds only agents that can't run here, or only blocked models, lists them with no "No model
        // matches." over them.
        let extras = PanelExtras {
            empty: panel.rows.is_empty() && !(searching && !(missing.is_empty() && blocked.is_empty())),
            auto_any: session.is_none() && !searching && self.offers_auto_any(),
            pinned_note: !panel.rows.is_empty() && session.is_none() && !searching && panel.starred == 0,
            missing: missing.len(),
            missing_settings: query.trim().is_empty(),
            blocked: blocked.len(),
        };
        let items = super::code_picker::panel_list(&panel, extras);
        // Each row agent's catalog, read once for the whole list.
        let mut catalogs: Vec<(SessionAgent, Vec<nexus_workbench::agent_models::Model>)> = Vec::new();
        for row in &panel.rows {
            if !catalogs.iter().any(|(agent, _)| *agent == row.agent) {
                catalogs.push((row.agent, self.agent_catalog(row.agent)));
            }
        }
        let launch_model = self.form_launch_model();
        let picked = catalogs
            .iter()
            .map(|(agent, catalog)| {
                let model = match session.as_ref() {
                    Some((current, model)) if current == agent => model.as_deref(),
                    Some(_) => None,
                    None => launch_model.as_deref(),
                };
                (*agent, listed_pick_in(catalog, model))
            })
            .collect();
        let sources = panel
            .rows
            .iter()
            .enumerate()
            .map(|(ix, row)| source_at(&panel, ix).unwrap_or_else(|| Source::of(row.agent)))
            .collect();
        let org = self
            .org_scope
            .account(cx)
            .map(|account| account.org_name.clone())
            .filter(|org| !org.is_empty())
            .unwrap_or_else(|| "our organization".into());
        LaunchList {
            names: RowNames::read(&catalogs, plain),
            panel,
            items,
            sources,
            missing_view: self.missing_view(cx),
            missing,
            blocked,
            blocked_harness,
            org,
            picked,
            session,
            searching,
            plain,
        }
    }

    /// The calm panel's "More models" row, after the pinned models: the cursor is on it.
    pub(super) fn cursor_on_all_models(&self, cx: &App) -> bool {
        let panel = self.launch_panel(cx);
        panel.calm && self.composer.state(cx).picker.cursor == panel.rows.len()
    }

    /// "More models": the panel lists every model, by source.
    pub(super) fn browse_all_models(&mut self, cx: &mut Context<Self>) {
        self.composer.edit(cx, |composer, _| composer.picker.browse = true);
        self.sync_model_rows(cx);
        cx.notify();
    }

    /// A row's name: the model's, or for the agent's own default the model it runs ("Opus 5.5").
    fn row_name(&self, row: &LaunchRow) -> String {
        let names = RowNames::read(&[(row.agent, self.agent_catalog(row.agent))], self.chat_picker());
        names
            .name(row)
            .map_or_else(|| row.model.clone().unwrap_or_default(), str::to_owned)
    }

    /// Pick a row: its agent (with what was last picked for it), then its model, and close the menu.
    pub(super) fn pick_launch_row(&mut self, row: LaunchRow, window: &mut Window, cx: &mut Context<Self>) {
        self.use_launch_row(row, true, window, cx);
    }

    /// Make a row the new session's model, then close the menu when `close` says so. A click keeps it open on the
    /// row's settings (`panel_state.rs`).
    fn use_launch_row(&mut self, row: LaunchRow, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.code_form.via_for(row.agent);
        let forced = self.row_forced_via(&row);
        let name = self.row_name(&row);
        if !self.select_launch_row(row) {
            return;
        }
        // The pick changed what the person pays: the note line says so, once (rule M3).
        if let Some(via) = forced.filter(|via| Some(*via) != before) {
            let payer = self.via_name(via, cx);
            self.composer
                .pass_note(super::gauge_look::forced_note(&payer, &name), cx);
        }
        self.refresh_auto_route(cx);
        // Another agent may read its plan on demand (`plan_probe.rs`).
        self.probe_plans_in_view(cx);
        if close {
            self.overlay.close_launch_menu();
            self.focus_composer(window, cx);
        }
        cx.notify();
    }

    /// Make a row the new session's model, its agent with what was last picked for it, and keep the panel open.
    /// Whether the row could be picked.
    fn select_launch_row(&mut self, row: LaunchRow) -> bool {
        if !self.can_pick_launch_row(&row) {
            return false;
        }
        // A row of OpenCode's Gateway set runs on the organization's budget, one of its own providers on its plan: the
        // pick sets who pays with the model (`opencode_rows::pick_via`).
        let via = super::opencode_rows::pick_via(row.agent, self.opencode_sets(), self.launch_row_source(&row));
        self.code_form.auto_any = false;
        if self.code_form.agent != row.agent {
            self.code_form.take_agent(row.agent);
        }
        if let Some(via) = via {
            self.code_form.provider = None;
            self.code_form.set_via(Some(via));
        }
        self.code_form.effort = self.launch_row_effort(&row);
        self.code_form.pick_catalog_model(row.model);
        true
    }

    /// The group a panel row lists under: the source of the catalog that lists it, else its agent's own.
    fn launch_row_source(&self, row: &LaunchRow) -> super::code_picker::Source {
        super::code_picker::source_of(&self.launch_picker_catalog(), row)
            .unwrap_or_else(|| super::code_picker::Source::of(row.agent))
    }

    fn select_launch_options_row(&mut self, row: LaunchRow) {
        if self.code_form.server_models().is_none() || self.code_form.agent != row.agent {
            self.select_launch_row(row);
        }
    }

    /// Whether the panel offers "Auto · any agent": signed in, on this computer, with two or more installed agents that
    /// Auto routes.
    pub(super) fn offers_auto_any(&self) -> bool {
        matches!(self.auth, super::Auth::SignedIn)
            && !self.chat_picker()
            && !self.cloud_ui.on
            && self.harness_machine().is_none()
            && SessionAgent::ALL
                .into_iter()
                .filter(|agent| crate::agents::modes::takes_auto(*agent) && self.picker_agent_installed(*agent))
                .count()
                >= 2
    }

    /// Pick "Auto · any agent": Gateway picks the agent, the model and who pays, the plan first.
    pub(super) fn pick_auto_any(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.offers_auto_any() {
            return;
        }
        self.code_form.pick_auto_any();
        self.refresh_auto_route(cx);
        self.overlay.close_launch_menu();
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Pick a row of the model menu and close it: for the open session when its chip opened it, else for the new
    /// session.
    pub(super) fn pick_model_row(&mut self, row: LaunchRow, window: &mut Window, cx: &mut Context<Self>) {
        self.use_model_row(row, true, window, cx);
    }

    /// Use a row of the model menu, then close it when `close` says so. Another agent's row in an open session asks to
    /// switch first, with the menu closed (`agent_switch.rs`).
    pub(super) fn use_model_row(&mut self, row: LaunchRow, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        let open =
            self.overlay.launch_menu() == Some(LaunchMenu::Model) || self.dock_menu_is(super::code_dock::Menu::Model);
        if !open || !self.can_pick_launch_row(&row) || !self.launch_rows(cx).contains(&row) {
            return;
        }
        if matches!(self.view, View::Chat) {
            self.use_chat_row(row, close, window, cx);
            return;
        }
        if let Some((agent, _)) = self.session_pick() {
            if agent != row.agent {
                self.request_agent_switch(row, None, cx);
                return;
            }
            self.update_session(Some(row.model), None, None, cx);
            if close {
                self.close_dock_menu(cx);
                self.focus_composer(window, cx);
            } else if let View::Code(view) = &mut self.view {
                view.dock.menu = Some(super::code_dock::Menu::Model);
            }
            cx.notify();
        } else {
            self.use_launch_row(row, close, window, cx);
        }
    }

    /// The row in use: the open session's model, or the new session's. None on "Auto · any agent".
    fn in_use_launch_row(&self) -> Option<LaunchRow> {
        if self.session_pick().is_none() && self.code_form.auto_any {
            return None;
        }
        let (agent, model) = self.picked_pair();
        let server_models = self.session_pick().is_none() && self.code_form.server_models().is_some();
        Some(LaunchRow {
            agent,
            model: if server_models {
                None
            } else {
                self.listed_pick(agent, model.as_deref())
            },
        })
    }

    /// What the panel's list holds, for its state machine (`panel_state.rs`): each cursor place's kind, and the place of
    /// the row in use.
    pub(super) fn panel_places(&self, cx: &App) -> (Vec<PanelPlace>, Option<usize>) {
        let panel = self.launch_panel(cx);
        let missing = self.missing_panel_rows(cx).len();
        let in_use = self
            .in_use_launch_row()
            .and_then(|row| panel.rows.iter().position(|each| *each == row));
        let places = std::iter::repeat_n(PanelPlace::Model, panel.rows.len())
            .chain(std::iter::repeat_n(PanelPlace::CantRun, missing))
            .chain(panel.calm.then_some(PanelPlace::More))
            .collect();
        (places, in_use)
    }

    /// Run an event of the model panel through its state machine and do what it says (`panel_state.rs`).
    /// The rows are as the panel last drew them: it syncs them as it draws (`render_launch_model_menu`), and the keys
    /// before they call in.
    pub(super) fn run_panel_event(&mut self, event: PanelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.launch_rows(cx);
        let missing = self.missing_panel_rows(cx);
        let (places, in_use) = self.panel_places(cx);
        let cursor = self.composer.state(cx).picker.cursor;
        let (next, effect) = panel_state::step(
            cursor,
            event,
            PanelView {
                places: &places,
                in_use,
            },
        );
        if next != cursor {
            self.composer.edit(cx, |composer, _| composer.picker.cursor = next);
            self.reveal_model_cursor(cx);
        }
        match effect {
            Some(PanelEffect::Use(ix)) => {
                if let Some(row) = rows.get(ix).cloned() {
                    self.use_model_row(row, false, window, cx);
                }
            }
            Some(PanelEffect::UseAndClose(ix)) => {
                if let Some(row) = rows.get(ix).cloned() {
                    self.use_model_row(row, true, window, cx);
                }
            }
            Some(PanelEffect::Fix(ix)) => {
                if let Some(row) = ix.checked_sub(rows.len()).and_then(|ix| missing.get(ix)).copied() {
                    self.pick_missing_row(row, window, cx);
                }
            }
            Some(PanelEffect::Browse) => self.browse_all_models(cx),
            Some(PanelEffect::Close) => self.dismiss_code_model_menu(window, cx),
            None => {}
        }
        cx.notify();
    }

    /// Open the model menu's search empty and focused, with the cursor on the picked row.
    pub(super) fn prepare_model_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.view, View::Code(_)) {
            self.refresh_picker_harness(cx);
        }
        self.reset_model_search(window, cx);
        self.composer.edit(cx, |composer, _| composer.picker.browse = false);
        // The pane opens on the model in use (`panel_state.rs`, Opened).
        let picked = self.in_use_launch_row();
        let cursor = self
            .launch_rows(cx)
            .iter()
            .position(|row| Some(row) == picked.as_ref())
            .unwrap_or(0);
        self.composer.edit(cx, |composer, _| composer.picker.cursor = cursor);
        self.composer
            .edit(cx, |composer, _| composer.picker.cursor_on_open = true);
        self.reveal_model_cursor(cx);
    }

    /// 1 to 9 (on an empty search) or Ctrl+1 to Ctrl+9 on the new-session screen: the pinned model at that place.
    /// Whether the key picked one.
    /// The place counts the favorites the panel lists (and badges), not the stored ones, so a favorite whose agent or
    /// model is gone shifts no shortcut.
    pub(super) fn pick_favorite(&mut self, place: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let listed = super::code_picker::listed_favorites(
            &self.launch_picker_catalog(),
            self.launch_picker_ready(),
            &self.code_form.favorites(),
        );
        match listed.get(place) {
            Some(row) => {
                self.pick_key_row(row.clone(), window, cx);
                true
            }
            None => false,
        }
    }

    /// 0 on the panel with an empty search: Auto. "Auto · any agent" on this computer; on the chat's panel, the Nexus
    /// agent's Auto row.
    pub(super) fn pick_auto_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let auto = LaunchRow {
            agent: SessionAgent::Nexus,
            model: None,
        };
        if self.offers_auto_any() {
            self.pick_auto_any(window, cx);
        } else if self.launch_rows(cx).contains(&auto) {
            self.pick_key_row(auto, window, cx);
        }
    }

    /// A row a key picked: the open chat's model on the chat's panel, else the new session's.
    fn pick_key_row(&mut self, row: LaunchRow, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.view, View::Chat) {
            self.pick_chat_row(row, window, cx);
        } else {
            self.pick_launch_row(row, window, cx);
        }
    }

    /// Mod+Enter and the pin button: pin the row, or unpin it. The redraw's row sync keeps the cursor on its model.
    pub(super) fn toggle_pin(&mut self, row: &LaunchRow, cx: &mut Context<Self>) {
        if self.code_form.toggle_favorite(row) {
            cx.notify();
        }
    }

    /// The pin in a model's details pane: on when the model is pinned. A full Pinned says so instead of pinning.
    pub(super) fn pin_button(&self, row: LaunchRow, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let pinned = self.code_form.favorites().contains(&row);
        let full = !pinned && self.code_form.pins_full();
        let name = if pinned { "Unpin" } else { "Pin" };
        div()
            .id("launch-detail-pin")
            .flex_none()
            .p(px(5.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|style| menu_item_hover(style, palette))
            .when(!full, |button| button.tip_icon(name))
            .when(full, |button| {
                button
                    .aria_label(name)
                    .tip_disabled("Pinned holds 9 models. Unpin one to add another.")
            })
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_pin(&row, cx)))
            .child(Icon::new(Lucide::Pin).size(px(15.)).text_color(if pinned {
                palette.foreground
            } else {
                palette.faint.opacity(0.6)
            }))
    }

    /// Close either Code model menu and return keyboard input to its composer.
    pub(super) fn dismiss_code_model_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.view, View::Code(_)) {
            self.close_dock_menu(cx);
        } else if self.overlay.launch_menu() == Some(LaunchMenu::Model) {
            self.close_launch_menu(cx);
        }
        self.focus_composer(window, cx);
    }

    /// The model panel: the list on the left, Pinned first and then each installed agent's models, and
    /// the highlighted row's settings on the right: a pin, who pays, the reasoning and the permissions. A new
    /// session's panel and an open session's share it; a session keeps its agent and has no pin or payer.
    pub(super) fn render_launch_model_menu(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        // The rows follow catalogs, machines, Favorites, the search and the organization's policy, which change in too
        // many places to list. The cursor keeps its row as they change: reconciled here, before the rows draw.
        self.sync_model_rows(cx);
        if !self.launch_picker_ready() {
            let line = self
                .picker_harness_error()
                .unwrap_or("Checking agents and models…")
                .to_string();
            return render_model_status(model_panel_width(self.window_width()), line.into(), palette, cx);
        }
        let session = self.session_pick();
        let plain = self.chat_picker();
        let launch = std::rc::Rc::new(self.launch_list(cx));
        let rows = launch.panel.rows.len();
        let missing = launch.missing.clone();
        // The list lays out and builds only the items near the screen. It counts the items just built, so a search
        // narrows it without building the rows off screen.
        let picker = &self.composer.state(cx).picker;
        picker.sync(launch.items.len());
        let list = {
            let launch = launch.clone();
            gpui_kit::list(
                picker.list.clone(),
                cx.processor(move |this, ix: usize, _, cx| {
                    let item = launch.items.item(ix);
                    // Every item carries the 1px the list's rows are apart.
                    div()
                        .w_full()
                        .pb(px(1.))
                        .children(item.map(|item| this.render_launch_item(item, &launch, palette, cx)))
                        .into_any_element()
                }),
            )
            .size_full()
        };
        let at_missing = self.missing_at_cursor(rows, &missing, cx);
        let enter = enter_hint(at_missing, self.code_form.missing_open);
        let keys = panel_keys(enter, session.is_none(), palette);
        let detail = match launch.panel.rows.get(self.composer.state(cx).picker.cursor) {
            Some(row) if plain => Some(self.render_gateway_detail(row.clone(), palette, cx)),
            Some(row) => Some(self.render_model_detail(row.clone(), session.is_some(), palette, cx)),
            None => at_missing.map(|row| self.render_missing_detail(row, palette, cx)),
        };

        let parts = PanelParts {
            width: model_panel_width(self.window_width()),
            frosted: self.frosted(cx),
            search: Input::new(&self.composer.state(cx).picker.search)
                .appearance(false)
                .into_any_element(),
            list: list.into_any_element(),
            keys,
            detail: detail.map(IntoElement::into_any_element),
        };
        render_model_panel(parts, palette, cx)
    }

    /// One item of the model panel's list. The list builds only the items near the screen, so this runs for what a
    /// person can see.
    fn render_launch_item(
        &self,
        item: super::code_picker::PanelItem,
        launch: &LaunchList,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use super::code_picker::PanelItem;
        match item {
            PanelItem::Empty => render_empty(launch.searching, launch.plain, palette),
            PanelItem::Heading(heading) => render_heading(heading, palette),
            PanelItem::PinnedNote => render_pinned_note(palette),
            PanelItem::AutoAgent => render_auto_any_row(self, palette, cx),
            PanelItem::Model(ix) => self.render_model_row(ix, launch, palette, cx),
            PanelItem::MoreModels => render_more_models_row(self, launch.panel.rows.len(), palette, cx),
            PanelItem::Gap => render_gap(),
            PanelItem::Missing(ix) => match launch.missing.get(ix).copied() {
                Some(row) => {
                    let first = launch.panel.rows.len();
                    self.render_missing_row(&launch.missing_view, row, first + ix, palette, cx)
                }
                None => div().into_any_element(),
            },
            PanelItem::MissingSettings => self.render_missing_settings(palette, cx),
            PanelItem::Blocked(ix) => match launch.blocked.get(ix) {
                Some(row) => {
                    let fixer = self.fixer(cx);
                    super::blocked_models::render_unavailable(
                        row,
                        launch.blocked_harness,
                        &launch.org,
                        &fixer,
                        palette,
                        cx,
                    )
                }
                None => div().into_any_element(),
            },
        }
    }

    /// One of the panel's model rows, at its place in the rows.
    fn render_model_row(&self, ix: usize, launch: &LaunchList, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = launch.panel.rows.get(ix) else {
            return div().into_any_element();
        };
        let favorite = ix < launch.panel.starred;
        let source = launch
            .sources
            .get(ix)
            .copied()
            .unwrap_or_else(|| super::code_picker::Source::of(row.agent));
        let runs_by =
            (source == super::code_picker::Source::Plans || row.agent.coding().is_some()).then(|| label(row.agent));
        let picked = launch.picked.get(&row.agent).and_then(|model| model.as_deref());
        let picked = self.launch_row_picked_in(row, launch.session.as_ref(), picked);
        let maker = if launch.plain {
            let model = row.model.as_deref();
            let catalog_maker = model
                .and_then(|id| self.models.iter().find(|choice| choice.id == id))
                .map(|choice| choice.maker.as_str());
            provider_model_maker(model, catalog_maker)
        } else {
            Some(harness_mark(row.agent).into())
        };
        let name = launch
            .names
            .name(row)
            .map_or_else(|| row.model.clone().unwrap_or_default(), str::to_owned);
        let look = ModelRowLook {
            name,
            runs_by: runs_by.map(String::from),
            mark: maker.map(|maker| maker_mark(&maker, 13., palette)),
            favorite,
            picked,
        };
        render_model_row(self, ix, look, palette, cx)
    }

    /// Whether a row is the model the session runs, or the one the new session will.
    fn launch_row_picked(&self, row: &LaunchRow, session: Option<&(SessionAgent, Option<String>)>) -> bool {
        let launch_model = self.form_launch_model();
        let model = match session {
            Some((agent, model)) if *agent == row.agent => model.as_deref(),
            Some(_) => None,
            None => launch_model.as_deref(),
        };
        let picked = listed_pick_in(&self.agent_catalog(row.agent), model);
        self.launch_row_picked_in(row, session, picked.as_deref())
    }

    /// [`Workspace::launch_row_picked`] with the agent's model as `listed_pick_in` gives it already read, so a list
    /// reads each catalog once.
    fn launch_row_picked_in(
        &self,
        row: &LaunchRow,
        session: Option<&(SessionAgent, Option<String>)>,
        picked: Option<&str>,
    ) -> bool {
        /// "anthropic/claude-opus-5-5" and "claude-opus-5-5" are the same model.
        fn raw(id: &str) -> &str {
            id.rsplit('/').next().unwrap_or(id)
        }
        match session {
            Some((agent, _)) if *agent != row.agent => false,
            Some(_) => picked.map(raw) == row.model.as_deref().map(raw),
            None => {
                let form = &self.code_form;
                !form.auto_any && form.agent == row.agent && picked.map(raw) == row.model.as_deref().map(raw)
            }
        }
    }

    /// The model panel's right pane for the highlighted row (`model_detail.rs` draws it).
    fn render_model_detail(&self, row: LaunchRow, in_session: bool, palette: Palette, cx: &mut Context<Self>) -> Div {
        let look = self.detail_look(&row, in_session, palette, cx);
        render_model_detail(row, look, palette, cx)
    }

    /// What the model panel's right pane shows for `row`.
    fn detail_look(&self, row: &LaunchRow, in_session: bool, palette: Palette, cx: &mut Context<Self>) -> DetailLook {
        let form = &self.code_form;
        let picked = self.launch_row_picked(row, self.session_pick().as_ref());
        let session = self.code_session().filter(|_| in_session);
        let values = session.map(|session| session.picker_values());
        let new_local = !in_session && self.is_local();

        // A server with its own models changes what runs, so it stays here. A provider that only brings a key changes
        // who pays: it is a choice in the gauge's Who pays (`who_pays.rs`).
        let providers: Vec<ProviderLook> = if new_local {
            form.providers
                .iter()
                .filter(|provider| provider.agents.contains(&row.agent) && provider.server_models.is_some())
                .map(|choice| {
                    let on = form.provider.as_ref() == Some(&choice.id);
                    let server_models = match (&choice.server_models, on) {
                        (Some(models), true) => models
                            .iter()
                            .map(|model| (model.clone(), form.selected_server_model() == Some(model.as_str())))
                            .collect(),
                        _ => Vec::new(),
                    };
                    ProviderLook {
                        id: choice.id.clone(),
                        name: choice.name.clone(),
                        on,
                        server_models,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        // Beside a server, the plan is the way back from it.
        let plan = (new_local && local_plan_agent(row.agent) && !providers.is_empty()).then(|| {
            (
                plan_payer_label(row.agent),
                form.agent == row.agent && form.selected_provider().is_none_or(|on| on.server_models.is_none()),
            )
        });
        // A model that needs a payer says so in one line; a pick moves who pays there (rule M3).
        let forced = (!in_session)
            .then(|| self.row_forced_via(row))
            .flatten()
            .filter(|via| Some(*via) != form.via_for(row.agent))
            .map(|via| self.forced_line(row, via, cx));

        let efforts = self.row_efforts(row.agent, row.model.as_deref());
        let effort = match (&values, picked) {
            (Some(values), true) => values.effort,
            (Some(values), false) => self.panel_session_effort(row, values.effort),
            (None, _) => self.launch_row_effort(row),
        };

        // A new session's Speed is the form's, on the row it would start; an open session's is the session's.
        let speed = if in_session {
            self.code_session()
                .filter(|session| session.agent == row.agent)
                .filter(|session| {
                    super::code_dock::effort::has_fast(
                        row.agent,
                        session.via,
                        &self.agent_catalog(row.agent),
                        row.model.as_deref(),
                    )
                })
                .map(|session| {
                    let fast = session.fast_shown();
                    let off = session
                        .connection
                        .as_ref()
                        .and_then(|connection| connection.fast_off.as_deref());
                    (
                        fast,
                        super::code_dock::fast_hint(row.agent, fast.then_some(off).flatten()),
                    )
                })
        } else {
            self.row_has_fast(row)
                .then(|| (picked && form.fast, super::code_dock::fast_hint(row.agent, None)))
        };

        let mode_agent = session.map_or(row.agent, |session| session.agent);
        let started = session.and_then(|session| session.started_mode);
        let behavior = nexus_workbench::harness::harness(mode_agent);
        let mode = values.as_ref().map_or(form.mode, |values| values.mode);
        let mode = mode_for_agent(mode_agent, Some(mode));
        let modes = MODES
            .iter()
            .filter(|(each, ..)| behavior.offered_modes().contains(each))
            .map(|&(each, ..)| {
                let (name, _) = crate::agents::modes::mode_words(mode_agent, each);
                let hint = super::code_dock::mode_restart_hint(mode_agent, started, each)
                    .map_or_else(|| SharedString::from(name), SharedString::from);
                ModeLook {
                    mode: each,
                    hint,
                    on: mode == each,
                }
            })
            .collect();

        DetailLook {
            mark: maker_mark(harness_mark(row.agent), 16., palette),
            name: self.row_name(row),
            pin: (!in_session).then(|| self.pin_button(row.clone(), palette, cx).into_any_element()),
            configured: [
                row.model
                    .is_none()
                    .then(|| format!("Uses {}'s configured model.", label(row.agent))),
                forced,
            ]
            .into_iter()
            .flatten()
            .reduce(|first, second| format!("{first} {second}")),
            providers,
            plan,
            who_pays: None,
            efforts,
            effort,
            speed,
            modes,
            mode_words: crate::agents::modes::mode_words(mode_agent, mode),
            in_session,
            in_use: picked,
            using: (!picked).then(|| self.in_use_name()).flatten(),
        }
    }

    /// The name of the model in use, for a pane that previews another one.
    fn in_use_name(&self) -> Option<String> {
        if self.session_pick().is_none() && self.code_form.auto_any {
            return Some("Auto · any agent".into());
        }
        self.in_use_launch_row().map(|row| self.row_name(&row))
    }

    /// A control in the model panel's right pane. One on a row that is not picked picks it first, and the panel stays
    /// open.
    fn pick_detail_control(&mut self, row: LaunchRow, pick: DetailPick, cx: &mut Context<Self>) {
        match pick {
            DetailPick::Provider(id) => {
                if (self.code_form.provider.as_ref() != Some(&id) || self.failed_provider_draft().is_some())
                    && self.select_launch_row(row)
                {
                    self.clear_failed_provider_draft();
                    self.code_form.pick_local_provider(id);
                }
                cx.notify();
            }
            DetailPick::ServerModel(model) => {
                let catalog = self.agent_catalog(self.code_form.agent);
                self.code_form.pick_server_model(&model, &catalog);
                cx.notify();
            }
            DetailPick::Plan => {
                if self.select_launch_row(row.clone()) {
                    self.clear_failed_provider_draft();
                    self.code_form.pick_plan(row.agent);
                }
                cx.notify();
            }
            DetailPick::Effort { effort, in_session } => {
                if in_session && self.session_pick().is_some_and(|(agent, _)| agent != row.agent) {
                    self.request_agent_switch(row, effort, cx);
                } else if in_session {
                    let (model, effort, mode) = self.panel_session_update(&row, PanelPick::Effort(effort));
                    self.update_session_from_panel(model, effort, mode, cx);
                } else {
                    self.select_launch_options_row(row);
                    self.code_form.effort = effort;
                    if self.code_form.server_models().is_none() {
                        self.code_form.remember_model();
                    }
                    cx.notify();
                }
            }
            DetailPick::Fast(on) => self.pick_panel_fast(&row, on, cx),
            DetailPick::Mode(mode) => self.pick_panel_mode(row, mode, cx),
        }
    }

    /// A Permissions pick in the model panel. For a new session it picks the highlighted row first, as Who pays and
    /// Reasoning do. An open session takes the mode alone ([`Workspace::panel_session_update`]).
    pub(super) fn pick_panel_mode(&mut self, row: LaunchRow, mode: PermissionMode, cx: &mut Context<Self>) {
        if self.session_pick().is_some() {
            let (model, effort, mode) = self.panel_session_update(&row, PanelPick::Mode(mode));
            self.update_session_from_panel(model, effort, mode, cx);
        } else {
            self.select_launch_options_row(row);
            self.code_form.mode = mode;
            self.code_form.remember_mode();
            cx.notify();
        }
    }

    /// Whether a new session of `row` can start in fast mode: its model has fast mode on the route it would run, on this
    /// computer. A cloud start goes through Gateway, which takes no speed, so Cloud offers none; another machine's
    /// session sets it from the open session's panel.
    fn row_has_fast(&self, row: &LaunchRow) -> bool {
        let form = &self.code_form;
        // The picked agent's route is the one the start sends; another agent's is its row's.
        let via = if row.agent == form.agent {
            form.effective_via()
        } else {
            form.row_pay(row.agent, "").via
        };
        !self.cloud_ui.on
            && self.harness_machine().is_none()
            && super::code_dock::effort::has_fast(row.agent, via, &self.agent_catalog(row.agent), row.model.as_deref())
    }

    /// Whether the next session starts in fast mode: Speed is Fast, and the picked model has fast mode.
    pub(super) fn form_fast(&self) -> bool {
        let form = &self.code_form;
        form.fast
            && !form.auto_any
            && form.provider.is_none()
            && self.row_has_fast(&LaunchRow {
                agent: form.agent,
                model: form.model.clone(),
            })
    }

    /// A Speed pick in the model panel. For a new session it picks the highlighted row first, as Reasoning does. In an
    /// open session fast mode belongs to a model that has it, so on a row that is not the session's model it moves the
    /// session there too. The panel stays open.
    fn pick_panel_fast(&mut self, row: &LaunchRow, on: bool, cx: &mut Context<Self>) {
        if self.session_pick().is_none() {
            self.select_launch_options_row(row.clone());
            self.code_form.fast = on;
            cx.notify();
            return;
        }
        let model = self.panel_session_model(row);
        if model.is_some() {
            self.update_session(model, None, None, cx);
        }
        self.set_session_fast(on, cx);
        if let View::Code(view) = &mut self.view {
            view.dock.menu = Some(super::code_dock::Menu::Model);
        }
        cx.notify();
    }

    /// What an open session's panel control sends. A Reasoning level belongs to the highlighted row's model, so it
    /// moves the session to that row with it. A Permissions mode is the session's, not a model's, so it goes alone:
    /// the pane follows the pointer, which can cross other rows on its way there.
    pub(super) fn panel_session_update(&self, row: &LaunchRow, pick: PanelPick) -> SessionUpdate {
        match pick {
            PanelPick::Effort(effort) => (self.panel_session_model(row), Some(effort), None),
            PanelPick::Mode(mode) => (None, None, Some(mode)),
        }
    }

    /// The effort a New session would use with this row's agent and model.
    pub(super) fn launch_row_effort(&self, row: &LaunchRow) -> Option<Effort> {
        let form = &self.code_form;
        let effort = if form.agent == row.agent {
            form.effort
        } else {
            form.saved_pair(row.agent).1
        };
        effort::effort_after_model_change(
            row.agent,
            &self.agent_catalog(row.agent),
            row.model.as_deref(),
            effort::ModelEffort::Unlinked(effort),
        )
    }

    /// The model change needed to apply a panel control to its row.
    fn panel_session_model(&self, row: &LaunchRow) -> Option<Option<String>> {
        let pick = self.session_pick()?;
        (row.agent == pick.0 && !self.launch_row_picked(row, Some(&pick))).then(|| row.model.clone())
    }

    fn panel_session_effort(&self, row: &LaunchRow, current: Option<Effort>) -> Option<Effort> {
        let session = self.code_session().filter(|session| session.agent == row.agent)?;
        effort::effort_after_model_change(
            row.agent,
            &self.agent_catalog(row.agent),
            row.model.as_deref(),
            effort::ModelEffort::for_session(session.parent.as_deref(), current),
        )
    }

    /// A reasoning or permissions pick in an open session's panel: the session takes it and the panel stays open.
    fn update_session_from_panel(
        &mut self,
        model: Option<Option<String>>,
        effort: Option<Option<Effort>>,
        mode: Option<PermissionMode>,
        cx: &mut Context<Self>,
    ) {
        self.update_session(model, effort, mode, cx);
        if let View::Code(view) = &mut self.view {
            view.dock.menu = Some(super::code_dock::Menu::Model);
        }
        cx.notify();
    }

    /// The levels available on the picked model.
    pub(super) fn form_efforts(&self) -> Vec<(Effort, &'static str)> {
        self.row_efforts(self.code_form.agent, self.code_form.model.as_deref())
    }

    /// A model's efforts: what its agent reports for it (for Default, what Default runs), else the agent's known
    /// levels.
    pub(super) fn row_efforts(&self, agent: SessionAgent, model: Option<&str>) -> Vec<(Effort, &'static str)> {
        effort::options(agent, &self.agent_catalog(agent), model)
    }

    /// The latest sessions, the picked project's first, under the where line: "Pick up where you left off". Plain rows,
    /// no card: the status mark, the title, "{project} · {agent}" and the age.
    pub(super) fn render_recents(&self, palette: Palette, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let current = self.code_form.project.as_deref();
        // A deleted or archived session leaves this list with its sidebar row, not when the call answers.
        let exits = &self.sidebar.state(cx).row_exits;
        let mut sessions: Vec<_> = self
            .projects
            .iter()
            .flat_map(|project| {
                project
                    .sessions
                    .iter()
                    .filter(|session| !exits.leaving(&session.id))
                    .map(move |session| (project.id.as_str(), project.name.as_str(), session))
            })
            .collect();
        if sessions.is_empty() {
            return None;
        }
        sessions.sort_by(|(a_project, _, a), (b_project, _, b)| {
            (Some(*b_project) == current)
                .cmp(&(Some(*a_project) == current))
                .then_with(|| crate::code::list_order(a, b))
        });
        let now = crate::code::now_ms();
        let rows = sessions.into_iter().take(RECENTS).map(|(_, project, session)| {
            let id = session.id.clone();
            h_flex()
                .id(SharedString::from(format!("recent-{}", session.id)))
                .h(px(32.))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(6.))
                .text_size(px(13.))
                .line_height(px(18.))
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover))
                .on_click(cx.listener(move |this, _, window, cx| this.open_code(&id, window, cx)))
                .child(
                    div()
                        .flex_none()
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(super::sidebar::status_mark(&session.id, session.status, palette)),
                )
                .child(
                    div()
                        .flex_shrink(1.)
                        .min_w(px(0.))
                        .truncate()
                        .text_color(palette.foreground)
                        .child(session.title.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(format!("{project} · {}", label(session.agent))),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(crate::code::age(session.updated_at, now)),
                )
        });
        let head = h_flex()
            .h(px(28.))
            .px(px(8.))
            .justify_between()
            .text_size(px(12.))
            .text_color(palette.faint)
            .child("Pick up where you left off")
            .child(
                div()
                    .id("recents-all")
                    .cursor_pointer()
                    .text_color(palette.muted)
                    .hover(|style| style.text_color(palette.foreground))
                    .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx)))
                    .child("All sessions"),
            );
        // On a background, the list sits on frosted glass (`backdrop.rs`) so it reads over the art.
        let frosted = self.frosted(cx);
        Some(
            v_flex()
                .w_full()
                .when(frosted, |list| {
                    list.relative()
                        .p(px(6.))
                        .rounded(px(16.))
                        .border_1()
                        .border_color(palette.border)
                        .child(super::backdrop::frost(
                            16.,
                            crate::frost::Look::now(&palette).surface,
                            Some(palette.border),
                        ))
                })
                .child(head)
                .children(rows),
        )
    }

    pub(super) fn render_new_code(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let link_note = self.link_note.as_ref().map(|note| {
            home_note(
                note.text.clone(),
                self.render_link_note_actions(note, palette, cx),
                palette,
            )
        });
        if self.ide_active() {
            return div()
                .id("ide-project-chat")
                .debug_selector(|| "ide-project-chat".into())
                .size_full()
                .overflow_y_scroll()
                .child(
                    v_flex()
                        .min_h_full()
                        .w_full()
                        .justify_end()
                        .p(px(crate::side::INSET))
                        .gap(px(8.))
                        .children(self.render_usage_warning(palette, cx))
                        .children(self.render_setup_line(palette, cx))
                        .children(link_note)
                        .children(self.render_home_read_only(palette, cx))
                        // The where line is the composer's strip (`composer_strip.rs`), or under a classic box.
                        .child(self.composer.element())
                        .children(self.classic_where_line(false, palette, cx)),
                )
                .into_any_element();
        }
        // The art behind the window marks this screen, and its "Background" button is last, over the scrolling column,
        // so it takes its clicks.
        let (art, background) = self.render_backdrop(palette, cx);
        let root = v_flex().relative().size_full().child(art);
        let root = root.child(
            div().id("new-code").size_full().overflow_y_scroll().child(
                v_flex()
                    .min_h_full()
                    .w_full()
                    .max_w(px(self.composer_width()))
                    .mx_auto()
                    .justify_center()
                    .px(px(24.))
                    .py(px(48.))
                    .child(self.render_launch_head(palette))
                    // On Cloud, the setup card or the repository picker stands in for the composer until they are done.
                    .child(
                        div()
                            .mt(px(20.))
                            .w_full()
                            .child(match self.render_cloud_instead(palette, cx) {
                                Some(instead) => instead,
                                // Who pays is in the model panel, so the plan's usage stays by the composer.
                                None => v_flex()
                                    .w_full()
                                    .gap(px(8.))
                                    .children(self.render_usage_warning(palette, cx))
                                    .child(self.composer.element())
                                    .into_any_element(),
                            }),
                    )
                    // The where line is the composer's strip, under its box (`composer_strip.rs`), or 8px under a
                    // classic box.
                    .children(
                        self.classic_where_line(self.code_form.plain, palette, cx)
                            .map(|line| line.mt(px(8.))),
                    )
                    .children(
                        self.render_setup_line(palette, cx)
                            .map(|line| div().mt(px(12.)).child(line)),
                    )
                    .children(link_note)
                    .children(
                        self.render_home_read_only(palette, cx)
                            .map(|line| div().mt(px(12.)).child(line)),
                    )
                    .children(self.render_recents(palette, cx).map(|recents| {
                        div()
                            .mt(px(if self.offer_setup_line() { 32. } else { 40. }))
                            .child(recents)
                    }))
                    .children(self.render_starters(palette, cx).map(|starters| {
                        div()
                            .mt(px(if self.offer_setup_line() { 32. } else { 40. }))
                            .child(starters)
                    })),
            ),
        );
        root.child(background).into_any_element()
    }
}

/// New session's drawing in `nexus-desktop-new-session` asks the window for its form and its menus.
impl ModelPanelHost for Workspace {
    fn dismiss_model_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_code_model_menu(window, cx);
    }

    fn picker_cursor(&self, cx: &App) -> usize {
        self.composer.state(cx).picker.cursor
    }

    fn panel_event(&mut self, event: PanelEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.run_panel_event(event, window, cx);
    }

    fn pick_detail(&mut self, row: LaunchRow, pick: DetailPick, cx: &mut Context<Self>) {
        self.pick_detail_control(row, pick, cx);
    }
}

impl NewSessionHost for Workspace {
    fn form(&self) -> &CodeForm {
        &self.code_form
    }

    fn form_mut(&mut self) -> &mut CodeForm {
        &mut self.code_form
    }

    fn launch_box(&self, id: &'static str, width: f32, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        Workspace::launch_box(self, id, width, palette, cx)
    }

    fn close_launch_menu(&mut self, cx: &mut Context<Self>) {
        Workspace::close_launch_menu(self, cx);
    }

    fn launch_menu(&self) -> Option<LaunchMenu> {
        self.overlay.launch_menu()
    }

    fn toggle_launch_menu(&mut self, menu: LaunchMenu, window: &mut Window, cx: &mut Context<Self>) {
        Workspace::toggle_launch_menu(self, menu, window, cx);
    }

    fn menu_side(&self) -> &super::menu_side::MenuSide {
        &self.menu_side
    }

    fn sections(&self) -> &[crate::project_groups::Section] {
        self.groups.groups.sections()
    }

    fn section_pending(&self) -> Option<&str> {
        self.groups.section_pending.as_deref()
    }

    fn section_scroll(&self) -> &ScrollHandle {
        &self.groups.section_scroll
    }

    fn pick_section(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.pick_new_session_section(id, cx);
    }

    /// A row of "Runs on": with no project, this computer and Cloud keep it so; a server opens its project.
    fn pick_machine(&mut self, pick: MachinePick, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            MachinePick::Here if self.new_plain() => {
                self.overlay.close_launch_menu();
                self.leave_cloud(cx);
                cx.notify();
            }
            MachinePick::Here => {
                self.run_picked(false, cx);
                self.run_on(None, window, cx);
            }
            MachinePick::Cloud => {
                if !self.new_plain() {
                    self.run_picked(true, cx);
                }
                self.pick_cloud(window, cx)
            }
            MachinePick::Server(id) => {
                self.run_picked(false, cx);
                self.run_on(Some(&id), window, cx)
            }
            MachinePick::Running(id) => self.run_on_running(&id, window, cx),
            MachinePick::AddServer => {
                self.overlay.close_launch_menu();
                self.open_settings(super::SettingsSection::Page(crate::pages::PageId::Servers), window, cx);
                return;
            }
        }
        // The picked row is gone, and a keyboard pick had the focus on it: the person goes on typing.
        if self.overlay.launch_menu().is_none() {
            self.focus_composer(window, cx);
        }
    }

    fn pick_workspace(&mut self, pick: WorkspacePick, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            // The menu stays open on the branches to start from (`base_pick.rs`).
            WorkspacePick::Worktree => self.choose_worktree(window, cx),
            // The third choice, as the Nexus app's: someone's pull request, checked out in the reviews folder.
            WorkspacePick::Review => self.choose_review(window, cx),
            WorkspacePick::ProjectFolder => {
                self.code_form.worktree = false;
                self.code_form.review.clear();
                self.code_form.remember();
                self.overlay.close_launch_menu();
                cx.notify();
            }
        }
    }

    fn pick_any_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_auto_any(window, cx);
    }

    fn browse_all_models(&mut self, cx: &mut Context<Self>) {
        Workspace::browse_all_models(self, cx);
    }

    fn launch_menu_body(&self, menu: LaunchMenu, plain: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        match menu {
            LaunchMenu::Project => self.render_project_menu(plain, palette, cx),
            LaunchMenu::Machine => self.render_machine_menu(palette, cx),
            LaunchMenu::Workspace => self.render_workspace_menu(palette, cx),
            _ => div().into_any_element(),
        }
    }

    fn new_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_section_for_new_session(window, cx);
    }
}

/// The usage gauge's parts (`Workspace::usage_parts`): the donut (or the Gateway's gauge), the 5-hour number, and the
/// hover that names each limit.
pub(super) struct UsageParts {
    /// The share used of the limit the gauge shows, 0 to 100.
    pub used: Option<i64>,
    pub low: bool,
    pub text: Option<String>,
    pub hint: String,
}

/// The limit the donut shows: the plan's 5-hour limit, else the tightest one the session's `model` works against. None
/// when the plan cannot be read, as [`nexus_workbench::allowance::limiting_for`] decides.
pub(super) fn five_hour<'a>(
    plan: Option<&'a nexus_workbench::plans::PlanUsage>,
    model: Option<&str>,
    now: i64,
) -> Option<nexus_workbench::allowance::Allowance<'a>> {
    use nexus_workbench::allowance::{self, Allowance};
    let tightest = allowance::limiting_for(plan, model, now)?;
    plan?
        .limits
        .iter()
        .find(|limit| limit.label == "Session")
        .and_then(|limit| allowance::left(limit).map(|left| Allowance { limit, left }))
        .or(Some(tightest))
}

/// The donut's hover: each shared limit, how much is used and when it resets; or why the plan cannot be read.
pub(super) fn usage_hint(source: nexus_workbench::allowance::Source, read: PlanRead<'_>, now: i64) -> String {
    use nexus_workbench::allowance::{self, Allowance};
    let name = source.name();
    let plan = match read {
        PlanRead::Checking => return format!("Checking your {name} plan usage…"),
        PlanRead::Failed(error) => return format!("Could not read your {name} plan usage: {error}"),
        PlanRead::NotReported(agent) => return unreported_plan_note(agent),
        PlanRead::Read(None) => return super::usage_meter::no_signed_in_note(source),
        PlanRead::Read(Some(plan)) => plan,
    };
    if let Some(error) = &plan.error {
        return format!("Could not read your {name} plan usage: {error}");
    }
    let usage = crate::agents::ui(plan.agent).plan_usage_details(plan, now);
    if let Some(ref detail) = usage
        && !detail.has_limit
    {
        return detail.note.clone();
    }
    if plan
        .limits
        .iter()
        .any(|limit| limit.resets_at.is_some_and(|at| at <= now))
    {
        return format!("A {name} limit just reset. Reading it again…");
    }
    let mut lines: Vec<String> = plan
        .limits
        .iter()
        // A plan's shared limits, and every group's (Antigravity's model groups).
        .filter(|limit| limit.label == "Session" || limit.label == "Weekly" || !limit.models.is_empty())
        .filter_map(|limit| {
            let left = allowance::left(limit)?;
            let reset = allowance::reset_text(&Allowance { limit, left }, now, &chrono::Local);
            Some(format!(
                "{}: {}% used. {reset}",
                allowance::limit_label(&limit.label),
                100 - left
            ))
        })
        .collect();
    if lines.is_empty() {
        return if plan.google_cloud {
            nexus_workbench::plans::CLOUD_USAGE_NOTE.into()
        } else {
            format!("Your {name} plan reported no usage limits.")
        };
    }
    if let Some(detail) = usage.filter(|detail| !detail.note.is_empty()) {
        lines.push(detail.note);
    }
    lines.join("\n")
}

/// Who pays, by name: "Claude plan", "ChatGPT plan", or the organization's budget. Never "Credits" or "key".
/// Subtitle of the Auto row. Before access loads (`None`) it says "checking", like the chip does.
fn auto_row_hint(resolved: Option<Payer>, plans: bool, agent: SessionAgent, org: &str) -> String {
    match resolved.unwrap_or(Payer::Checking) {
        Payer::Checking => "Checking who pays…".into(),
        Payer::None => "Nobody can pay yet".into(),
        payer => {
            let name = payer_name(payer, agent, org).unwrap_or_default();
            if plans {
                format!("Uses {name} now")
            } else {
                format!("{name} pays")
            }
        }
    }
}

pub(super) fn plan_payer_label(agent: SessionAgent) -> String {
    agent.configured_provider().map_or_else(
        || format!("{} plan", crate::pages::subscriptions::vendor(agent)),
        String::from,
    )
}

/// `None` when nobody is paying: `Payer::None` and `Payer::Checking` must not name a payer that cannot pay.
fn payer_name(payer: Payer, agent: SessionAgent, org: &str) -> Option<String> {
    match payer {
        Payer::None | Payer::Checking => None,
        Payer::Plan => Some(plan_payer_label(agent)),
        _ if org.is_empty() => Some("Team budget".into()),
        _ => Some(format!("{org} budget")),
    }
}

#[cfg(test)]
mod tests {
    fn server_form(models: &[&str]) -> super::CodeForm {
        use super::*;
        let id = nexus_workbench::provider::InstanceId::new("server:test".into());
        CodeForm {
            agent: SessionAgent::Opencode,
            provider: Some(id.clone()),
            providers: vec![LocalProviderChoice {
                id,
                name: "Server".into(),
                agents: vec![SessionAgent::Opencode],
                server_models: Some(models.iter().map(|model| (*model).into()).collect()),
            }],
            ..CodeForm::default()
        }
    }

    #[test]
    fn grok_can_start_on_its_own_local_plan() {
        use super::*;
        let mut form = CodeForm {
            local_subscription: true,
            ..CodeForm::default()
        };
        form.apply_defaults(ProjectDefaults {
            agent: Some(crate::agents::grok_for_test()),
            ..Default::default()
        });
        assert_eq!(form.agent, crate::agents::grok_for_test());
        assert!(!form.needs_local_provider());
        assert_eq!(form.effective_via(), Via::Subscription);
        assert_eq!(form.mode, PermissionMode::Default);
    }

    #[test]
    fn the_first_provider_choice_is_used_once_and_survives_a_project_pick() {
        use super::*;
        let sample = server_form(&["team/model"]);
        let mut form = CodeForm {
            local_subscription: true,
            ..CodeForm::default()
        };
        form.begin_first_provider(sample.provider);
        assert!(form.provider_loading());
        form.update_provider_choices(sample.providers);
        assert_eq!(form.agent, SessionAgent::Opencode);
        assert_eq!(form.selected_server_model(), Some("team/model"));
        form.apply_defaults(ProjectDefaults {
            agent: Some(SessionAgent::Codex),
            ..Default::default()
        });
        assert_eq!(form.agent, SessionAgent::Opencode);
        assert!(form.finish_first_provider());
        assert!(form.provider.is_none());
        assert_eq!(form.effective_via(), Via::Subscription);
        assert!(!form.finish_first_provider());
    }

    #[test]
    fn a_first_openai_key_does_not_replace_the_subscription_agent() {
        use super::*;
        let id = nexus_workbench::provider::InstanceId::new("key:test".into());
        let mut form = CodeForm {
            local_subscription: true,
            ..CodeForm::default()
        };
        form.begin_first_provider(Some(id.clone()));
        form.update_provider_choices(vec![LocalProviderChoice {
            id,
            name: "OpenAI".into(),
            agents: vec![SessionAgent::Codex],
            server_models: None,
        }]);
        assert_eq!(form.agent, SessionAgent::Codex);
        form.remember(); // The project picker remembers the project.
        assert!(form.finish_first_provider());
        form.apply_defaults(ProjectDefaults::default());
        assert_eq!(form.agent, SessionAgent::Claude);
        form.apply_defaults(ProjectDefaults {
            agent: Some(SessionAgent::Codex),
            ..Default::default()
        });
        assert_eq!(form.agent, SessionAgent::Codex);
        assert_eq!(form.effective_via(), Via::Subscription);
    }

    #[test]
    fn a_new_server_session_needs_a_saved_model_or_a_single_default() {
        let mut empty = server_form(&[]);
        assert!(empty.server_model_blocker().is_some());
        empty.pick_server_model("team/model", &[]);
        assert!(empty.model.is_none());

        let mut many = server_form(&["team/model", "team/other"]);
        assert!(many.server_model_blocker().is_some());
        many.pick_server_model("zai/glm-5.3", &[]);
        assert!(many.model.is_none());
        assert!(many.server_model_blocker().is_some());
        many.pick_server_model("team/model", &[]);
        assert_eq!(many.model.as_deref(), Some("team/model"));
        assert!(many.server_model_blocker().is_none());
        many.providers[0].server_models = Some(vec!["team/other".into()]);
        assert!(many.server_model_blocker().is_some());

        let single = server_form(&["team/model"]);
        assert!(single.model.is_none());
        assert!(single.server_model_blocker().is_none());
    }

    #[test]
    fn a_server_provider_starts_at_default_and_a_server_model_checks_the_level() {
        use super::*;
        use nexus_workbench::agent_models::Model;
        let mut form = server_form(&["team/model"]);
        let provider = form.provider.take().unwrap();
        form.model = Some("previous-model".into());
        form.effort = Some(Effort::High);
        form.pick_local_provider(provider);
        assert_eq!((form.model.as_deref(), form.effort), (None, None));

        let catalog = [Model {
            id: "team/model".into(),
            name: "Team model".into(),
            efforts: vec![Effort::Low],
            synthetic_default: false,
            resolved_id: None,
            fast: false,
        }];
        form.effort = Some(Effort::High);
        form.pick_server_model("team/model", &catalog);
        assert_eq!((form.model.as_deref(), form.effort), (Some("team/model"), None));
        form.effort = Some(Effort::Low);
        form.pick_server_model("team/model", &catalog);
        assert_eq!(form.effort, Some(Effort::Low));
    }

    #[test]
    fn saved_auto_does_not_restore_a_hidden_effort() {
        use super::*;
        for auto in [super::super::code_picker::AUTO, crate::model::AUTO] {
            let mut form = form(json!({"models":{"codex":{"model":auto,"effort":"high"}}}));
            form.take_agent(SessionAgent::Codex);
            assert_eq!((form.model.as_deref(), form.effort), (Some(auto), None));
        }
    }

    #[test]
    fn auto_any_agent_drops_a_saved_local_provider() {
        // A provider picked signed out stays on the form after sign-in; Auto runs on Gateway, never on that provider.
        let mut form = server_form(&["team/model"]);
        form.pick_auto_any();
        assert!(form.provider.is_none());
        assert_eq!(form.model.as_deref(), Some(super::super::code_picker::AUTO));
    }

    #[test]
    fn a_projects_own_agent_or_model_ends_auto_any_and_none_keeps_it() {
        use super::*;
        let mut form = CodeForm::default();
        form.pick_auto_any();
        form.apply_defaults(ProjectDefaults::default());
        assert!(form.auto_any);
        assert_eq!(form.model.as_deref(), Some(super::super::code_picker::AUTO));
        form.apply_defaults(ProjectDefaults {
            agent: Some(SessionAgent::Codex),
            model: Some("gpt-6.1-sol".into()),
            ..ProjectDefaults::default()
        });
        assert!(!form.auto_any);
        assert_eq!(form.model.as_deref(), Some("gpt-6.1-sol"));
    }

    #[test]
    fn auto_any_agent_runs_the_named_agent_on_auto_and_a_row_pick_ends_it() {
        use super::*;
        let mut form = CodeForm::default();
        form.access = Some(crate::code_run::AgentAccess {
            subscriptions: true,
            answer: None,
        });
        form.via = Some(Via::Nexus);
        form.pick_auto_any();
        assert!(form.auto_any);
        assert_eq!(form.model.as_deref(), Some(super::super::code_picker::AUTO));
        // Plan first, whatever the agent's own saved payer.
        assert_eq!(form.effective_via(), Via::Subscription);
        form.take_auto_agent(SessionAgent::Codex);
        assert_eq!(form.agent, SessionAgent::Codex);
        assert_eq!(form.model.as_deref(), Some(super::super::code_picker::AUTO));
        assert_eq!(form.effective_via(), Via::Subscription);
        // The one-session API choice holds across agents too.
        form.api_once = true;
        assert_eq!(form.effective_via(), Via::Nexus);
        // Plans off: Gateway pays.
        form.api_once = false;
        form.access = Some(crate::code_run::AgentAccess {
            subscriptions: false,
            answer: None,
        });
        assert_eq!(form.effective_via(), Via::Nexus);
        // An explicit payer pick ends Auto across agents.
        form.set_via(Some(Via::Subscription));
        assert!(!form.auto_any);
    }

    #[test]
    fn auto_row_says_checking_until_access_loads() {
        use super::{Payer, SessionAgent, auto_row_hint};
        assert_eq!(
            auto_row_hint(None, true, SessionAgent::Claude, "Acme"),
            "Checking who pays…"
        );
        assert_eq!(
            auto_row_hint(None, false, SessionAgent::Claude, "Acme"),
            "Checking who pays…"
        );
        assert_eq!(
            auto_row_hint(Some(Payer::Credits), false, SessionAgent::Claude, "Acme"),
            "Acme budget pays"
        );
    }

    #[test]
    fn payer_name_only_names_states_that_can_pay() {
        use super::{Payer, SessionAgent, payer_name};
        assert_eq!(payer_name(Payer::Checking, SessionAgent::Claude, "Acme"), None);
        assert_eq!(payer_name(Payer::None, SessionAgent::Claude, "Acme"), None);
        assert_eq!(
            payer_name(Payer::Plan, SessionAgent::Claude, "Acme").as_deref(),
            Some("Claude plan")
        );
        assert_eq!(
            payer_name(Payer::Plan, SessionAgent::Codex, "Acme").as_deref(),
            Some("ChatGPT plan")
        );
        assert_eq!(
            payer_name(Payer::Key, SessionAgent::Claude, "Acme").as_deref(),
            Some("Acme budget")
        );
        assert_eq!(
            payer_name(Payer::Credits, SessionAgent::Claude, "").as_deref(),
            Some("Team budget")
        );
    }

    use super::*;
    use core::prelude::v1::test;

    fn claude_plan(session: f64, weekly: f64) -> nexus_workbench::plans::PlanUsage {
        use nexus_workbench::plans::{Limit, PlanUsage};
        PlanUsage {
            agent: SessionAgent::Claude,
            account: None,
            email: None,
            plan: Some("Claude Max".into()),
            signed_in: true,
            active: true,
            limits: vec![
                Limit {
                    models: Vec::new(),
                    label: "Session".into(),
                    used_percent: session,
                    resets_at: Some(10_000),
                },
                Limit {
                    models: Vec::new(),
                    label: "Weekly".into(),
                    used_percent: weekly,
                    resets_at: Some(20_000),
                },
            ],
            resets: None,
            error: None,
            no_reading: None,
            google_cloud: false,
            unavailable: false,
            source: nexus_workbench::plans::PlanSource::Live,
            fetched_at: None,
        }
    }

    #[test]
    fn the_donut_shows_the_five_hour_limit_even_when_the_week_is_tighter() {
        let plan = claude_plan(28., 60.);
        let shown = five_hour(Some(&plan), None, 0).expect("a reading");
        assert_eq!((shown.limit.label.as_str(), shown.left), ("Session", 72));
        let mut weekly_only = claude_plan(0., 60.);
        weekly_only.limits.remove(0);
        let shown = five_hour(Some(&weekly_only), None, 0).expect("a reading");
        assert_eq!((shown.limit.label.as_str(), shown.left), ("Weekly", 40));
    }

    #[test]
    fn antigravity_donut_shows_the_session_models_group() {
        use nexus_workbench::allowance::Source;
        use nexus_workbench::plans::{Limit, PlanUsage};
        let group = |label: &str, model: &str, used_percent: f64| Limit {
            models: vec![model.into()],
            label: label.into(),
            used_percent,
            resets_at: Some(10_000),
        };
        let plan = PlanUsage {
            limits: vec![
                group("Weekly · Gemini", "Gemini 3.8 Flash", 4.),
                group("Weekly · Claude and GPT", "Claude Opus 4.6", 50.),
            ],
            ..claude_plan(0., 0.)
        };
        let shown = five_hour(Some(&plan), Some("gemini-3.8-flash-high"), 0).expect("a reading");
        assert_eq!((shown.limit.label.as_str(), shown.left), ("Weekly · Gemini", 96));
        let shown = five_hour(Some(&plan), None, 0).expect("a reading");
        assert_eq!(shown.left, 50);
        let hint = usage_hint(Source::Plan(SessionAgent::Antigravity), PlanRead::Read(Some(&plan)), 0);
        assert!(hint.contains("· Gemini"), "{hint}");
        assert!(hint.contains("· Claude and GPT"), "{hint}");
    }

    #[test]
    fn nexus_and_plans_with_readers_do_not_use_the_unreported_plan_state() {
        use nexus_workbench::allowance::Source;
        assert!(PlanRead::not_reported(Source::Nexus).is_none());
        for agent in [SessionAgent::Claude, SessionAgent::Codex, SessionAgent::Antigravity] {
            assert!(PlanRead::not_reported(Source::Plan(agent)).is_none());
        }
    }

    #[cfg(feature = "grok")]
    #[test]
    fn grok_donut_shows_only_current_usage() {
        use nexus_workbench::allowance::Source;
        use nexus_workbench::plans::{Limit, PlanUsage};

        let agent = crate::agents::grok_for_test();
        let source = Source::Plan(agent);
        let mut plan = PlanUsage::signed_out(agent, None);
        assert_eq!(
            usage_hint(source, PlanRead::Read(None), 0),
            "Run `grok login` in your terminal."
        );

        plan.signed_in = true;
        assert_eq!(
            usage_hint(source, PlanRead::Read(Some(&plan)), 0),
            "Run `grok` in a terminal to load your Grok plan usage."
        );
        assert!(five_hour(Some(&plan), None, 0).is_none());

        plan.fetched_at = Some(0);
        assert_eq!(
            usage_hint(source, PlanRead::Read(Some(&plan)), 0),
            "Nexus can't read this Grok plan's usage yet. Run `grok` in a terminal, then type `/usage` to see it."
        );
        assert!(five_hour(Some(&plan), None, 0).is_none());

        plan.limits.push(Limit {
            models: vec![],
            label: "Weekly".into(),
            used_percent: 6.,
            resets_at: Some(600_000),
        });
        plan.source = nexus_workbench::plans::PlanSource::Cached {
            checked_at: plan.fetched_at.expect("the fixture has a fetch time"),
        };
        let fresh = usage_hint(source, PlanRead::Read(Some(&plan)), 0);
        assert!(fresh.starts_with("Weekly limit: 6% used. Resets in 10 min"));
        assert!(fresh.contains("As of today at "));
        assert!(fresh.ends_with("Run `grok` to refresh."));
        assert_eq!(five_hour(Some(&plan), None, 0).unwrap().left, 94);

        assert_eq!(
            usage_hint(source, PlanRead::Read(Some(&plan)), 600_000),
            "Run `grok` in a terminal to load this week's Grok plan usage."
        );
        assert!(five_hour(Some(&plan), None, 600_000).is_none());
    }

    #[test]
    fn the_donut_hover_says_why_it_cannot_read_the_plan() {
        use nexus_workbench::allowance::Source;
        let claude = Source::Plan(SessionAgent::Claude);
        assert_eq!(
            usage_hint(claude, PlanRead::Checking, 0),
            "Checking your Claude plan usage…"
        );
        assert_eq!(
            usage_hint(claude, PlanRead::Failed("timed out"), 0),
            "Could not read your Claude plan usage: timed out"
        );
        assert_eq!(
            usage_hint(claude, PlanRead::Read(None), 0),
            "No signed-in Claude plan for this session's account."
        );
        let mut failed = claude_plan(0., 0.);
        failed.error = Some("Sign in again".into());
        assert_eq!(
            usage_hint(claude, PlanRead::Read(Some(&failed)), 0),
            "Could not read your Claude plan usage: Sign in again"
        );
        let plan = claude_plan(28., 60.);
        assert_eq!(
            usage_hint(claude, PlanRead::Read(Some(&plan)), 15_000),
            "A Claude limit just reset. Reading it again…"
        );
        let hint = usage_hint(claude, PlanRead::Read(Some(&plan)), 0);
        assert!(hint.starts_with("5-hour limit: 28% used. Resets in"), "{hint}");
        assert!(hint.contains("\nWeekly limit: 60% used. Resets in"), "{hint}");
    }

    fn project(id: &str) -> crate::code::CodeProject {
        crate::code::CodeProject {
            id: id.into(),
            name: id.into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: Vec::new(),
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }
    }

    /// After an organization switch the old projects are gone, so a pick from the old organization is dropped, and
    /// the new organization's first project takes its place once they are read.
    #[test]
    fn a_pick_from_another_organization_gives_way_to_this_ones_first_project() {
        assert_eq!(
            project_pick(Some("a"), &[project("a"), project("b")], |_| false).as_deref(),
            Some("a")
        );
        assert_eq!(project_pick(Some("old"), &[], |_| false), None);
        assert_eq!(
            project_pick(Some("old"), &[project("x"), project("y")], |_| false).as_deref(),
            Some("x")
        );
        assert_eq!(project_pick(None, &[project("x")], |_| false).as_deref(), Some("x"));
    }

    /// A form with these remembered picks and no organization, so nothing is written.
    fn form(remembered: Value) -> CodeForm {
        CodeForm {
            remembered,
            ..CodeForm::default()
        }
    }

    /// Gateway's answer: Claude's API runs on the organization's key, Codex's on `codex_gateway`; both plans can run.
    fn access(subscriptions: bool, codex_gateway: Value) -> AgentAccess {
        AgentAccess {
            subscriptions,
            answer: Some(json!({ "agents": [
                { "agent": "claude", "route": "gateway", "from": "default", "routes": [
                    { "route": "gateway", "access": "byok", "available": true },
                    { "route": "subscription", "available": true, "plan": "Claude" }
                ] },
                { "agent": "codex", "route": "gateway", "from": "default", "routes": [
                    codex_gateway,
                    { "route": "subscription", "available": true, "plan": "ChatGPT" }
                ] }
            ] })),
        }
    }

    fn pay(pick: Option<Via>, via: Via, payer: Payer) -> RowPay {
        RowPay { pick, via, payer }
    }

    /// Another agent's row shows that agent's saved payer, which picking the row restores, not the picked agent's.
    #[test]
    fn who_pays_for_a_row_reads_its_own_agents_saved_pick() {
        let byok = json!({ "route": "gateway", "access": "byok", "available": true });
        let mut form = form(json!({ "via": { "claude": "subscription", "codex": "nexus" } }));
        form.access = Some(access(true, byok));
        form.take_agent(SessionAgent::Claude);
        assert_eq!(
            form.row_pay(SessionAgent::Claude, "Acme"),
            pay(Some(Via::Subscription), Via::Subscription, Payer::Plan)
        );
        assert_eq!(
            form.row_pay(SessionAgent::Codex, "Acme"),
            pay(Some(Via::Nexus), Via::Nexus, Payer::Key)
        );
        // The reverse: the picked agent on the API, the other saved on its plan.
        form.via = Some(Via::Nexus);
        form.remembered["via"]["codex"] = json!("subscription");
        assert_eq!(
            form.row_pay(SessionAgent::Codex, "Acme"),
            pay(Some(Via::Subscription), Via::Subscription, Payer::Plan)
        );
        // No saved pick for the row's agent is Auto, even when the picked agent has one.
        form.remembered["via"]["codex"] = Value::Null;
        assert_eq!(
            form.row_pay(SessionAgent::Codex, "Acme"),
            pay(None, Via::Nexus, Payer::Key)
        );
        // What picking the row restores is what the row showed.
        form.take_agent(SessionAgent::Codex);
        assert_eq!(form.via, None);
        form.remembered["via"]["claude"] = json!("subscription");
        assert_eq!(form.via_for(SessionAgent::Claude), Some(Via::Subscription));
    }

    /// Nexus, plans off, Gateway not answered yet, and an API route that cannot run.
    #[test]
    fn who_pays_for_a_row_without_a_plan_or_an_answer() {
        let byok = json!({ "route": "gateway", "access": "byok", "available": true });
        let mut form = form(json!({ "via": { "claude": "subscription", "nexus": "subscription" } }));
        form.access = Some(access(true, byok.clone()));
        form.take_agent(SessionAgent::Claude);
        // Nexus always runs on credits.
        assert_eq!(
            form.row_pay(SessionAgent::Nexus, "Acme"),
            pay(Some(Via::Subscription), Via::Nexus, Payer::Credits)
        );
        // Plans off: the API pays whatever was picked, and its segment is the one marked, as the budget line says.
        form.access = Some(access(false, byok));
        let plans_off = form.row_pay(SessionAgent::Claude, "Acme");
        assert_eq!(plans_off, pay(Some(Via::Subscription), Via::Nexus, Payer::Key));
        assert_eq!(plans_off.marked(), Some(Via::Nexus));
        // Gateway has not answered: checking, and the saved pick stays marked until it does.
        form.access = None;
        let checking = form.row_pay(SessionAgent::Claude, "Acme");
        assert_eq!(checking, pay(Some(Via::Subscription), Via::Nexus, Payer::Checking));
        assert_eq!(checking.marked(), Some(Via::Subscription));
        // Codex's API cannot run: none pays on it, and Auto goes to the plan.
        let unavailable = json!({ "route": "gateway", "access": null, "available": false });
        form.access = Some(access(true, unavailable));
        form.remembered["via"]["codex"] = json!("nexus");
        assert_eq!(
            form.row_pay(SessionAgent::Codex, "Acme"),
            pay(Some(Via::Nexus), Via::Nexus, Payer::None)
        );
        form.remembered["via"]["codex"] = Value::Null;
        assert_eq!(
            form.row_pay(SessionAgent::Codex, "Acme"),
            pay(None, Via::Subscription, Payer::Plan)
        );
    }

    #[test]
    fn an_unset_workspace_uses_a_worktree() {
        assert!(CodeForm::default().worktree);
        for remembered in [Value::Null, json!({}), json!({ "workspace": "unknown" })] {
            let mut form = form(remembered);
            form.apply_defaults(ProjectDefaults::default());
            assert!(form.worktree);
        }
    }

    #[test]
    fn workspace_picks_and_project_defaults_override_the_first_choice() {
        for (pick, worktree) in [("folder", false), ("worktree", true)] {
            let mut form = form(json!({ "workspace": pick }));
            form.apply_defaults(ProjectDefaults::default());
            assert_eq!(form.worktree, worktree);
            form.apply_defaults(ProjectDefaults {
                workspace: Some(if worktree { WorksIn::Folder } else { WorksIn::Worktree }),
                ..ProjectDefaults::default()
            });
            assert_eq!(form.worktree, !worktree);
            form.apply_defaults(ProjectDefaults::default());
            assert_eq!(form.worktree, worktree);
        }
    }

    #[test]
    fn picking_a_plan_switches_agents_and_preserves_each_models_settings() {
        let mut form = form(json!({
            "models": {
                "claude": { "model": "sonnet", "effort": "high" },
                "codex": { "model": "gpt-5", "effort": "low" }
            },
            "via": { "codex": "nexus" }
        }));
        form.access = Some(AgentAccess {
            subscriptions: true,
            answer: None,
        });
        form.take_agent(SessionAgent::Claude);
        form.pick_plan(SessionAgent::Codex);
        assert_eq!(form.agent, SessionAgent::Codex);
        assert_eq!((form.model.as_deref(), form.effort), (Some("gpt-5"), Some(Effort::Low)));
        assert_eq!(form.effective_via(), Via::Subscription);
        assert_eq!(form.remembered["agent"], "codex");

        form.pick_plan(SessionAgent::Claude);
        assert_eq!(
            (form.model.as_deref(), form.effort),
            (Some("sonnet"), Some(Effort::High))
        );
        assert_eq!(form.effective_via(), Via::Subscription);
        // Re-picking the same plan keeps edits made in the model picker.
        form.model = Some("opus".into());
        form.pick_plan(SessionAgent::Claude);
        assert_eq!(form.model.as_deref(), Some("opus"));
        // Organization policy still wins over a pinned plan.
        form.access.as_mut().unwrap().subscriptions = false;
        assert_eq!(form.effective_via(), Via::Nexus);
    }

    #[test]
    fn a_projects_defaults_win_over_the_remembered_picks() {
        let mut form = form(json!({
            "agent": "claude", "mode": "plan", "workspace": "folder",
            "models": { "claude": { "model": "sonnet", "effort": "high" }, "codex": { "model": "gpt-5", "effort": "low" } }
        }));
        form.apply_defaults(ProjectDefaults {
            agent: Some(SessionAgent::Codex),
            model: Some("gpt-5-codex".into()),
            mode: None,
            workspace: Some(WorksIn::Worktree),
            runs_on: None,
        });
        assert_eq!(form.agent, SessionAgent::Codex);
        // The project's model, on the model's own default effort.
        assert_eq!((form.model.as_deref(), form.effort), (Some("gpt-5-codex"), None));
        // Unset in the project: the remembered pick.
        assert_eq!(form.mode, PermissionMode::Plan);
        assert!(form.worktree);
        // Another agent: its remembered pair, the project's model is not its.
        form.take_agent(SessionAgent::Claude);
        assert_eq!(
            (form.model.as_deref(), form.effort),
            (Some("sonnet"), Some(Effort::High))
        );

        // No defaults: back to the remembered picks.
        form.apply_defaults(ProjectDefaults::default());
        assert_eq!((form.agent, form.worktree), (SessionAgent::Claude, false));
    }

    #[test]
    fn nexus_can_restore_its_model_and_be_saved_as_a_favorite() {
        let mut form =
            form(json!({ "agent": "nexus", "models": {"nexus": {"model": "auto"}}, "favorites": ["nexus/auto"] }));
        form.apply_defaults(ProjectDefaults::default());
        assert_eq!(form.agent, SessionAgent::Nexus);
        assert_eq!(form.model.as_deref(), Some("auto"));
        form.via = Some(Via::Subscription);
        assert_eq!(form.effective_via(), Via::Nexus);
        assert_eq!(
            form.favorites(),
            vec![LaunchRow {
                agent: SessionAgent::Nexus,
                model: Some("auto".into())
            }]
        );
        form.remember();
        assert_eq!(form.remembered["agent"], "nexus");
    }

    #[test]
    fn another_project_drops_the_review_and_a_review_is_not_remembered() {
        let mut form = CodeForm::default();
        form.review.on = true;
        form.review.number = Some(42);
        form.remember();
        assert_eq!(form.remembered["workspace"], Value::Null);
        form.apply_defaults(ProjectDefaults::default());
        assert!(!form.review.on);
        assert_eq!(form.review.number, None);
    }

    #[test]
    fn a_projects_defaults_are_not_remembered_as_picks() {
        let mut form = form(json!({ "agent": "claude", "mode": "plan", "workspace": "folder" }));
        form.apply_defaults(ProjectDefaults {
            agent: Some(SessionAgent::Codex),
            model: Some("gpt-5".into()),
            mode: Some(PermissionMode::AcceptEdits),
            workspace: Some(WorksIn::Worktree),
            runs_on: None,
        });
        form.remember();
        assert_eq!(form.remembered["agent"], "claude");
        assert_eq!(form.remembered["mode"], "plan");
        assert_eq!(form.remembered["workspace"], "folder");
        assert!(form.remembered["models"]["codex"].is_null());
        // A pick of its own is remembered.
        form.mode = PermissionMode::Default;
        form.remember();
        assert_eq!(form.remembered["mode"], "default");
    }

    #[test]
    fn open_session_picks_restore_for_new_sessions_without_copying_unpicked_settings() {
        let saved = json!({
            "agent": "codex", "mode": "plan", "workspace": "worktree", "project": "saved-project",
            "models": {
                "claude": { "model": "sonnet", "effort": "high" },
                "codex": { "model": "gpt-5", "effort": "low" }
            },
            "favorites": ["codex/gpt-5"], "via": { "codex": "subscription" }
        });
        let mut choices = form(saved.clone());
        choices.apply_defaults(ProjectDefaults::default());
        choices.project = Some("saved-project".into());
        choices.remember_session_pick(SessionAgent::Codex, (Some("gpt-6.1".into()), Some(Effort::Ultra)));
        // A later favorite or payer change must not overwrite the saved pair with stale form values.
        choices.remember();
        let mut reopened = form(choices.remembered);
        reopened.apply_defaults(ProjectDefaults::default());
        assert_eq!(reopened.agent, SessionAgent::Codex);
        assert_eq!(reopened.model.as_deref(), Some("gpt-6.1"));
        assert_eq!(reopened.effort, Some(Effort::Ultra));
        assert_eq!(reopened.mode, PermissionMode::Plan);
        for field in ["workspace", "project", "favorites", "via"] {
            assert_eq!(reopened.remembered[field], saved[field]);
        }
        reopened.take_agent(SessionAgent::Claude);
        assert_eq!(reopened.model.as_deref(), Some("sonnet"));
        assert_eq!(reopened.effort, Some(Effort::High));
    }

    #[test]
    fn an_open_sessions_default_model_pick_clears_the_pair_and_keeps_the_mode() {
        let saved = json!({
            "agent": "codex", "mode": "plan",
            "models": { "codex": { "model": "gpt-5", "effort": "ultra" } }
        });
        let mut choices = form(saved.clone());
        choices.remember_session_pick(SessionAgent::Codex, (None, None));
        assert_eq!(choices.remembered["agent"], saved["agent"]);
        choices.apply_defaults(ProjectDefaults::default());
        assert_eq!((choices.model, choices.effort), (None, None));
        assert_eq!(choices.mode, PermissionMode::Plan);
    }

    #[test]
    fn an_open_sessions_mode_change_is_not_a_new_session_default() {
        let mut form = CodeForm::default();
        form.remembered = json!({ "agent": "claude", "mode": "plan" });
        form.apply_defaults(ProjectDefaults::default());
        // The open session's update carries a mode and no model: nothing reaches New session's choices.
        let pick = form.start_session_pick(SessionAgent::Claude, None);
        assert!(pick.model.is_none());
        assert_eq!(form.remembered["mode"], "plan");
        assert_eq!(form.mode, PermissionMode::Plan);
    }

    #[test]
    fn explicit_effort_on_a_project_model_is_remembered_and_can_be_cleared() {
        let mut choices = form(json!({ "models": { "codex": { "model": "gpt-5", "effort": "low" } } }));
        let defaults = ProjectDefaults {
            agent: Some(SessionAgent::Codex),
            model: Some("gpt-6.1".into()),
            ..ProjectDefaults::default()
        };
        choices.apply_defaults(defaults.clone());
        assert_eq!(choices.effort, None);
        choices.effort = Some(Effort::Ultra);
        choices.remember_model();
        choices.apply_defaults(defaults.clone());
        assert_eq!(choices.effort, Some(Effort::Ultra));
        choices.effort = None;
        choices.remember_model();
        choices.apply_defaults(defaults);
        assert_eq!(choices.effort, None);
    }

    #[test]
    fn explicit_project_mode_pick_is_remembered_but_project_precedence_stays() {
        let mut choices = form(json!({ "mode": "plan" }));
        let defaults = ProjectDefaults {
            mode: Some(PermissionMode::BypassPermissions),
            ..ProjectDefaults::default()
        };
        choices.apply_defaults(defaults.clone());
        choices.remember_mode();
        choices.apply_defaults(ProjectDefaults::default());
        assert_eq!(choices.mode, PermissionMode::BypassPermissions);
        choices.apply_defaults(defaults);
        assert_eq!(choices.mode, PermissionMode::BypassPermissions);
    }
}

#[cfg(test)]
#[path = "model_picker_tests.rs"]
mod model_picker_tests;
#[cfg(test)]
#[path = "new_session_settle_tests.rs"]
mod new_session_settle_tests;

#[cfg(test)]
#[path = "project_picker_tests.rs"]
mod project_picker_tests;

#[cfg(test)]
#[path = "runs_on_cloud_tests.rs"]
mod runs_on_cloud_tests;
