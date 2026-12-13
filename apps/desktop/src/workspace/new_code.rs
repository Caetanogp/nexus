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
use crate::workspace::MenuTrigger;
use crate::workspace::menu_item_hover;
use crate::workspace::overlay::{Overlay, OverlaySlot};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::Input;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::driver::label;
use nexus_workbench::event::{Effort, PermissionMode, SessionAgent, Via};
use nexus_workbench::project_defaults::{ProjectDefaults, Workspace as WorksIn};
use serde_json::{Value, json};

use super::code_dock::{EFFORTS, effort, menu_box, menu_label, menu_row};
use super::menu_side::Side;
use super::model_menu::{bottom_fade, harness_mark, maker_mark, provider_model_maker};
use super::place_links::{LinkNote, MissingRepo};
pub(super) use super::project_menu::ProjectPick;
use super::project_menu::{Badge, pick_row};
use super::usage_meter::{PlanRead, composer_plan_source, unreported_plan_note};
use super::{Auth, Place, View, Workspace, glyph};
pub(super) use crate::agents::agent_maker;
use crate::code_run::{AgentAccess, NewSession, Payer};
use crate::i18n::tr;
use crate::motion::{self, TweenExt as _};
use crate::palette::Palette;
pub(super) use crate::ui::card_buttons::mode_icon;
pub(super) use nexus_desktop_new_session::form::{
    CodeForm, LaunchList, LaunchRow, LocalProviderChoice, PINNED_MAX, PanelPick, PickerGroup, RowNames, RowPay,
    SessionPick, SessionUpdate, default_name, digit_badge, listed_pick_in, plan_only, project_pick, source_at,
};

mod who_pays;

/// How many of the project's sessions show under the composer.
const RECENTS: usize = 3;

/// The model panel's size; its list scrolls inside it.
const LAUNCH_BODY: f32 = 352.;
const PANEL_WIDTH: f32 = 572.;
/// How far the model panel keeps from the window's edges (`snap_to_window_with_margin`).
const PANEL_MARGIN: f32 = 8.;

/// The model panel's width in a window `window` wide: its full width, or the window's less its margins, so its right
/// pane never runs off a narrow window such as the Ask Nexus panel. Before the first frame (`0`), its full width.
pub(super) fn model_panel_width(window: f32) -> f32 {
    if window <= 0. {
        return PANEL_WIDTH;
    }
    PANEL_WIDTH.min(window - 2. * PANEL_MARGIN)
}

/// How far a menu under its chip drops as it opens (`motion::Phase::menu`: negative is down, away from the chip).
pub(super) const DROP: f32 = -4.;

/// The new session's menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LaunchMenu {
    Project,
    /// The section the session goes in, or none (`section_pick.rs`).
    Section,
    Workspace,
    /// Where it runs: this computer, Cloud, or a server.
    Machine,
    /// The model panel: the agent and its model, who pays, the reasoning and the permissions.
    Model,
    /// Which of the agent's plan accounts new sessions start on (`account_chip.rs`).
    Account,
    /// The effort chip's levels.
    Effort,
    /// The permission mode chip's modes.
    Mode,
    /// The screen's background (`backdrop.rs`).
    Background,
}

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
        self.open_new_code(window, cx);
        self.code_form.plain = self.new_session_plain(cx);
        self.plain_on_cloud(window, cx);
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

    /// A new session with no project runs on Cloud by default, where this build reaches it.
    fn plain_on_cloud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.code_form.plain && !self.cloud_ui.on && crate::cloud::get().is_some() {
            self.pick_cloud(window, cx);
        }
    }

    /// Whether New session opens with No project: the person last picked it, or has no project and did not pick Cloud.
    fn new_session_plain(&self, cx: &App) -> bool {
        let org = self.org_scope.account(cx).map(|account| account.org.clone());
        let plain = org.is_some_and(|org| crate::paths::new_session_defaults(&org)["plain"] == true);
        plain || (self.projects.iter().all(|project| project.empty_workspace) && !self.cloud_ui.on)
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
        self.code_form.project = project_pick(self.code_form.project.as_deref(), &self.projects);
        self.code_form.use_project();
        self.code_form.starting = None;
        self.code_form.api_once = false;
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
    /// organization's store just read), a pick that is gone gives way to the first project, as opening the form does.
    pub(super) fn repick_new_code_project(&mut self) {
        if !matches!(self.view, View::NewCode) {
            return;
        }
        let pick = project_pick(self.code_form.project.as_deref(), &self.projects);
        if pick != self.code_form.project {
            self.code_form.project = pick;
            self.code_form.use_project();
        }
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
            let found = self.projects.iter().find(|project| {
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
            self.probe_plans(cx);
        }
    }

    /// Reads the selected execution host's plans at most once a minute (the Nexus app's 60s refetch).
    pub(super) fn probe_plans(&mut self, cx: &mut Context<Self>) {
        if self.connection_open() {
            return;
        }
        let host = self
            .code_session()
            .and_then(|session| session.machine.clone())
            .or_else(|| {
                if matches!(self.view, View::NewCode) {
                    self.code_form
                        .project
                        .as_ref()
                        .and_then(|id| self.projects.iter().find(|p| &p.id == id))
                        .and_then(|p| p.machine.clone())
                } else {
                    None
                }
            });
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
        let reading = cx.spawn(async move |this, cx| {
            let plans = match host {
                Some(host) => {
                    let read = crate::machines::get().call(&host, "wb_plans", serde_json::json!({}));
                    crate::code_run::runtime()
                        .spawn(async move {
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
            let _ = this.update(cx, |this, cx| {
                this.plan_probe.finish(plans);
                this.refresh_auto_route(cx);
                cx.notify();
            });
        });
        self.plan_probe.run(reading);
    }

    /// The selected session or draft's payer, its plan as read, and whether a usage limit already stopped it.
    pub(super) fn composer_plan(&self) -> Option<(nexus_workbench::allowance::Source, PlanRead<'_>, bool)> {
        use nexus_workbench::allowance::{self, Login, Source};
        let session = self.code_session();
        if session.map_or(self.code_form.provider.is_some(), |session| session.saved_provider) {
            return None;
        }
        let (agent, via, connection, login, limited) = match session {
            Some(session) => (
                session.agent,
                session.via,
                session.connection.as_deref(),
                Login::Of(
                    session
                        .connection
                        .as_ref()
                        .map_or(session.account.as_deref(), |c| c.selected_account.as_deref()),
                ),
                session.limited.is_some(),
            ),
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

    /// The plan usage in the composer's toolbar, after the effort and in its faint ink: a donut of the 5-hour limit
    /// used, and its number. Hover names each shared limit and its reset; a click opens the usage popover in place
    /// (`usage_meter.rs`). A plan it cannot read leaves the donut hollow, and the hover says why.
    /// On Home (`home`), an agent with two or more plan accounts gets the plan chip instead: the same donut and number,
    /// with the account new sessions start on, and the accounts' menu (`account_chip.rs`).
    pub(super) fn render_usage_donut(
        &self,
        home: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let usage = self.usage_parts(palette);
        if home && self.has_account_chip() {
            return self.render_plan_chip(usage, palette, cx);
        }
        let UsageParts { mark, text, hint } = usage?;
        // A pick waits for the session's next turn (`session_accounts.rs`): the gauge still reads the account this turn
        // runs on, and says where the next one starts.
        let waiting = if home { None } else { self.waiting_account() };
        let hint = match &waiting {
            Some(name) => format!("Moves to {name} at the next turn. {hint}"),
            None => hint,
        };
        let open = self.overlay.usage_meter();
        let gauge = h_flex()
            .id("usage-donut")
            .role(Role::Button)
            .aria_label(SharedString::from(hint.clone()))
            .h(px(26.))
            .px(px(4.))
            .gap(px(5.))
            .rounded(px(6.))
            .text_size(px(13.))
            .text_color(palette.faint)
            .cursor_pointer()
            .hover(|style| style.text_color(palette.foreground))
            // The popover says what the tooltip does, so the tooltip rests while it is open.
            .when(!open, |gauge| {
                gauge.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(hint.clone()).build(window, cx)
                })
            })
            .menu_trigger(
                open,
                cx,
                |this| this.overlay.usage_meter(),
                |this, _, cx| this.toggle_usage_meter(cx),
            )
            .children(waiting.map(|_| {
                crate::motion::fade_in(
                    Icon::new(Lucide::Shuffle).size(px(12.)).text_color(palette.muted),
                    "usage-donut-waiting",
                )
            }))
            .child(mark)
            .children(text);
        Some(
            div()
                .relative()
                .child(gauge)
                .children(self.render_usage_meter(palette, cx))
                .into_any_element(),
        )
    }

    /// The usage gauge's parts: its mark, its number and its hover. None when the composer has no plan to read.
    pub(super) fn usage_parts(&self, palette: Palette) -> Option<UsageParts> {
        use nexus_workbench::allowance::{self, LOW_ALLOWANCE, Source};
        let (source, read, _) = self.composer_plan()?;
        let nexus = source == Source::Nexus;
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
        let hint = if nexus {
            "Nexus Gateway usage for the selected organization. Provider plan allowances are separate.".to_string()
        } else {
            usage_hint(source, read, now)
        };
        let mark = if nexus {
            Icon::new(Lucide::Gauge).size(px(14.)).into_any_element()
        } else {
            usage_donut(shown.map(|shown| shown.used()), low, palette).into_any_element()
        };
        // Low, the number says when it comes back: `92% · 41 min`.
        let text = shown.map(|shown| match shown.limit.resets_at {
            Some(at) if low => format!("{}% · {}", shown.used(), allowance::resets_in(at, now)),
            _ => format!("{}%", shown.used()),
        });
        Some(UsageParts { mark, text, hint })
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
        let base = form
            .base
            .for_project(&project_id)
            .filter(|_| form.worktree && !form.review.on);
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
            worktree: (form.worktree || form.review.on) && git,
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
        if let Some(project) = ready {
            self.open_new_code_in(project, window, cx);
            return;
        }
        let in_project = super::gateway_groups::gateway_id(&lead.id)
            .and_then(|id| self.gateway_view(cx)?.in_project(None, Some(id)));
        if let Some(project) = in_project {
            self.open_new_code(window, cx);
            self.code_form.project = None;
            let (repo, id, name) = (project.repo.clone(), project.id.clone(), project.name.clone());
            self.enter_project(Some(project), window, cx);
            if !self.cloud_ui.on {
                let summary = self
                    .org_scope
                    .projects_mode
                    .read(cx)
                    .gateway_projects()
                    .and_then(|listed| listed.projects.iter().find(|project| project.id == id).cloned());
                if let Some(summary) = summary {
                    super::project_clone_here::CloneHere::open(self, &summary, name, repo, window, cx);
                }
            }
            self.focus_composer(window, cx);
            cx.notify();
            return;
        }
        let Some(repo) = lead.remotes.first().and_then(|remote| crate::links::repo_ref(remote)) else {
            return;
        };
        self.open_new_code(window, cx);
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

    /// A new session in `project_id`, from its "+" in the sidebar or the project menu.
    pub(super) fn open_new_code_in(&mut self, project_id: String, window: &mut Window, cx: &mut Context<Self>) {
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
        self.cloud_ui.on = false;
        self.check_claude_trust(cx);
        self.cloud_ui.missing = None;
        self.code_form.remember();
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
        // The account menu shows what each account has left: a reading older than a minute is read again.
        if self.overlay.launch_menu() == Some(LaunchMenu::Account) {
            self.probe_plans(cx);
        }
        if self.overlay.launch_menu() == Some(LaunchMenu::Workspace)
            && self.code_form.worktree
            && !self.code_form.review.on
        {
            self.choose_worktree(window, cx);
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
        self.composer
            .edit(cx, |composer, _| composer.picker.who_pays_open = None);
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
        let project = (!plain)
            .then(|| {
                form.project
                    .as_ref()
                    .and_then(|id| self.projects.iter().find(|project| &project.id == id))
            })
            .flatten();
        let open = self.overlay.launch_menu();
        let frosted = self.frosted(cx);
        self.menu_side.track(open);
        let side = self.menu_side.side();
        // A chat started in a plain project names it; a cloud session names its repository (`RepoChip`).
        let plain_project = plain
            .then(|| match &self.groups.pending {
                Some(crate::project_groups::Home::Plain(id)) => {
                    self.groups.groups.projects.iter().find(|project| &project.id == id)
                }
                _ => None,
            })
            .flatten();
        let cloud_repo = (!plain && self.cloud_ui.on)
            .then(|| self.cloud_ui.repo.as_ref())
            .flatten();
        let missing = (!plain && !self.cloud_ui.on)
            .then(|| self.cloud_ui.missing_repo(cx).cloned())
            .flatten();
        let missing_on = missing
            .is_some()
            .then(|| self.cloud_ui.missing_on(cx).map(String::from))
            .flatten();
        let project_label: SharedString = match (project, plain_project, cloud_repo.or(missing.as_ref())) {
            (_, Some(named), _) => named.name.clone().into(),
            (_, _, Some(repo)) => repo.name.clone().into(),
            _ if !plain && self.cloud_ui.on => "Pick a repository".into(),
            (Some(project), _, _) => project.name.clone().into(),
            (None, _, _) if plain => "No project".into(),
            (None, _, _) => "Pick a project".into(),
        };
        // A session with a repository picks its section; one with none goes where it always went (`section_pick.rs`).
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
        let shows_section = super::section_pick::shows(plain, has_repository);
        let section_name: Option<SharedString> = (fitted && shows_section).then(|| {
            super::section_pick::chip_label(self.groups.groups.sections(), self.groups.section_pending.as_deref())
                .into()
        });
        let section_chip = shows_section
            .then(|| self.render_section_chip(project_label.clone(), side, frosted, section_icon, palette, cx));
        let project = project.filter(|_| !self.cloud_ui.on && missing.is_none());
        // Each chip's frame shrinks with its chip, so a long name truncates and never runs under the right half.
        let project_chip = div()
            .relative()
            .min_w_0()
            .child(
                context_chip(
                    "launch-project",
                    Lucide::Folder,
                    project_label,
                    Some(open == Some(LaunchMenu::Project)),
                    frosted,
                    palette,
                )
                .when(tier.short_project, |chip| chip.max_w(px(120.)))
                .menu_trigger(
                    open == Some(LaunchMenu::Project),
                    cx,
                    |this| this.overlay.launch_menu() == Some(LaunchMenu::Project),
                    |this, window, cx| this.toggle_launch_menu(LaunchMenu::Project, window, cx),
                ),
            )
            .when(open == Some(LaunchMenu::Project), |frame| {
                frame.child(self.menu_side.measure_chip())
            })
            .when_some(
                motion::presence("launch-project-menu", open == Some(LaunchMenu::Project), cx),
                |frame, phase| {
                    let menu = self.menu_side.fit(side, self.render_project_menu(plain, palette, cx));
                    frame.child(menu_beside(
                        side,
                        phase.menu("launch-project-menu", drop_for(side), menu),
                    ))
                },
            );
        let git = project.is_some_and(|project| project.branch.is_some());
        let workspace_chip = git.then(|| {
            let host = self.review_host();
            let label: String = match (form.review.on, form.review.number) {
                (true, Some(number)) => format!("Review {}", host.reference(number)),
                (true, None) => "Review".into(),
                _ if form.worktree => self.worktree_label(),
                _ => "Project folder".into(),
            };
            let icon = if form.review.on {
                Lucide::GitPullRequest
            } else if form.worktree {
                Lucide::GitBranch
            } else {
                Lucide::Folder
            };
            div()
                .relative()
                .min_w_0()
                .child(
                    context_chip(
                        "launch-workspace",
                        icon,
                        label.into(),
                        Some(open == Some(LaunchMenu::Workspace)),
                        frosted,
                        palette,
                    )
                    .menu_trigger(
                        open == Some(LaunchMenu::Workspace),
                        cx,
                        |this| this.overlay.launch_menu() == Some(LaunchMenu::Workspace),
                        |this, window, cx| this.toggle_launch_menu(LaunchMenu::Workspace, window, cx),
                    ),
                )
                .when(open == Some(LaunchMenu::Workspace), |frame| {
                    frame.child(self.menu_side.measure_chip())
                })
                .when_some(
                    motion::presence("launch-workspace-menu", open == Some(LaunchMenu::Workspace), cx),
                    |frame, phase| {
                        let menu = self.menu_side.fit(side, self.render_workspace_menu(palette, cx));
                        frame.child(menu_beside(
                            side,
                            phase.menu("launch-workspace-menu", drop_for(side), menu),
                        ))
                    },
                )
        });
        // Where it runs: the cloud, the project's server, or this computer.
        let cloud = self.cloud_ui.on;
        let server = project
            .and_then(|project| project.machine.as_deref())
            .or(missing_on.as_deref())
            .and_then(|machine| self.servers.iter().find(|server| server.id == machine));
        let default_chip = (!plain && cloud).then(|| self.default_chip(cx)).flatten();
        let (machine_icon, machine): (Lucide, SharedString) = match server {
            // The project's cloud default, as its own (`cloud_default.rs`).
            _ if default_chip.is_some() => (Lucide::Cloud, default_chip.unwrap_or_default()),
            _ if cloud => (Lucide::Cloud, "Cloud".into()),
            Some(server) => (Lucide::Server, server.name.clone().into()),
            None => (Lucide::Laptop, crate::code::THIS_COMPUTER.into()),
        };
        let shows_machine = self.account_gateway().is_some();
        let control_reason = self.account_control_reason();
        let machine_names: Vec<(SharedString, bool)> = if fitted {
            shows_machine
                .then(|| (machine.clone(), true))
                .into_iter()
                .chain(control_reason.map(|_| (crate::code::THIS_COMPUTER.into(), false)))
                .collect()
        } else {
            Vec::new()
        };
        let machine_chip = div()
            .relative()
            .min_w_0()
            .child(
                where_chip(
                    "launch-machine",
                    machine_icon,
                    machine,
                    Some(open == Some(LaunchMenu::Machine)),
                    frosted,
                    machine_icon_only,
                    palette,
                )
                .menu_trigger(
                    open == Some(LaunchMenu::Machine),
                    cx,
                    |this| this.overlay.launch_menu() == Some(LaunchMenu::Machine),
                    |this, window, cx| this.toggle_launch_menu(LaunchMenu::Machine, window, cx),
                ),
            )
            .when(open == Some(LaunchMenu::Machine), |frame| {
                frame.child(self.menu_side.measure_chip())
            })
            .when_some(
                motion::presence("launch-machine-menu", open == Some(LaunchMenu::Machine), cx),
                |frame, phase| {
                    let menu = self.menu_side.fit(side, self.render_machine_menu(palette, cx));
                    frame.child(menu_beside(
                        side,
                        phase.menu("launch-machine-menu", drop_for(side), menu),
                    ))
                },
            );
        let workspace_chip = workspace_chip.filter(|_| !cloud);
        // No project: nothing is cloned, so there is no branch to pick.
        let branch_chip = plain.then(|| {
            context_chip(
                "launch-branch",
                Lucide::GitBranch,
                "No branch".into(),
                None,
                frosted,
                palette,
            )
        });
        // The strip's left half (`composer_strip.rs`): it shrinks before the launch chips on its right do, and its
        // chips truncate rather than wrap.
        h_flex()
            .relative()
            .min_w_0()
            .gap(px(2.))
            .when(fitted, |row| row.child(fit.measure_names(machine_names, section_name)))
            // What and where sit together; the workspace follows.
            .child(project_chip)
            .children(section_chip)
            .children(branch_chip)
            .when(shows_machine, |row| row.child(machine_chip))
            .when_some(control_reason, |row, reason| {
                row.child(
                    h_flex()
                        .id("launch-local-machine")
                        .debug_selector(|| "launch-local-machine".into())
                        .flex_none()
                        .h(px(28.))
                        .map(|label| {
                            if machine_icon_only {
                                label.w(px(28.)).justify_center()
                            } else {
                                label.px(px(8.))
                            }
                        })
                        .gap(px(6.))
                        .text_size(px(13.))
                        .text_color(palette.faint)
                        .aria_label(reason)
                        .tooltip(move |window, cx| Tooltip::new(reason).build(window, cx))
                        .child(glyph(Lucide::Laptop, palette.faint).size(px(14.)))
                        .when(!machine_icon_only, |label| label.child(crate::code::THIS_COMPUTER)),
                )
            })
            .children(workspace_chip)
    }

    /// "Runs on" (`MachinePicker`): this computer, Cloud (a machine of its own, made when the session starts), or one of
    /// your servers with its status. With no project, this computer and Cloud keep it so; a server opens its project.
    fn render_machine_menu(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let plain = self.new_plain();
        let cloud = self.cloud_ui.on;
        // The project's default row is checked instead of Cloud while the session follows it.
        let following = (!plain).then(|| self.default_chip(cx)).flatten();
        let picked_server = self
            .code_form
            .project
            .as_ref()
            .and_then(|id| self.projects.iter().find(|project| &project.id == id))
            .and_then(|project| project.machine.clone())
            .or_else(|| self.cloud_ui.missing_on(cx).map(String::from));
        let servers: Vec<_> = self
            .servers
            .iter()
            .map(|server| {
                let id = server.id.clone();
                let hint = format!(
                    "{} · {}",
                    crate::machine_view::status_view(&server.status).label,
                    server.ssh
                );
                menu_row(
                    SharedString::from(format!("launch-machine-{}", server.id)),
                    server.name.clone().into(),
                    Some(hint.into()),
                    !cloud && !plain && picked_server.as_deref() == Some(server.id.as_str()),
                    palette,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.run_picked(false, cx);
                    this.run_on(Some(&id), window, cx)
                }))
            })
            .collect();
        self.launch_box("launch-machine-menu", 256., palette, cx)
            .child(menu_label("Runs on", palette))
            .child(
                menu_row(
                    "launch-machine-here",
                    crate::code::THIS_COMPUTER.into(),
                    Some(
                        if cfg!(target_os = "macos") {
                            "Stops when this Mac sleeps or Nexus quits"
                        } else {
                            "Stops when this computer sleeps or Nexus quits"
                        }
                        .into(),
                    ),
                    !cloud && (plain || picked_server.is_none()),
                    palette,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.new_plain() {
                        this.overlay.close_launch_menu();
                        this.leave_cloud(cx);
                        cx.notify();
                    } else {
                        this.run_picked(false, cx);
                        this.run_on(None, window, cx);
                    }
                })),
            )
            .child(match cloud_closed(self.cloud_ui.account.as_ref()) {
                // Cloud machines are unavailable: the row stays, greyed and inert, with why. No pick, no repository menu.
                Some(reason) => v_flex()
                    .child(
                        super::code_dock::menu_row_still(
                            "launch-machine-cloud-off",
                            "Cloud".into(),
                            Some(CLOUD_HINT.into()),
                            false,
                            palette,
                        )
                        .debug_selector(|| "launch-machine-cloud-off".into())
                        .opacity(super::projects_mode::UNAVAILABLE)
                        .cursor_default()
                        .on_click(|_, _, cx| cx.stop_propagation()),
                    )
                    .child(cloud_closed_note(reason, palette))
                    .into_any_element(),
                None => menu_row(
                    "launch-machine-cloud",
                    "Cloud".into(),
                    Some(CLOUD_HINT.into()),
                    cloud && following.is_none(),
                    palette,
                )
                .debug_selector(|| "launch-machine-cloud".into())
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.new_plain() {
                        this.run_picked(true, cx);
                    }
                    this.pick_cloud(window, cx)
                }))
                .into_any_element(),
            })
            // A project's own choice (`projects_mode.rs`, `cloud_default.rs`): greyed while projects are off. Cloud
            // above still runs a repository in the cloud in both modes.
            .children(
                (!plain)
                    .then(|| {
                        let row = self.default_row(cx);
                        super::projects_mode::cloud_default_row(self.project_cloud(cx), row, palette)
                    })
                    .flatten(),
            )
            .children(servers)
            .child(div().h(px(8.)))
            .child(
                menu_row("launch-add-server", "Add a server…".into(), None, false, palette).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.overlay.close_launch_menu();
                        this.open_settings(super::SettingsSection::Page(crate::pages::PageId::Servers), window, cx);
                    },
                )),
            )
            .into_any_element()
    }

    /// Run the new session on this computer (None) or on server `server`: its latest project, as a server's + does.
    pub(super) fn run_on(&mut self, server: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_plain();
        self.overlay.close_launch_menu();
        // The repository picked stays picked: its copy there, else the offer to clone it there or run it in the cloud.
        let wanted = self
            .cloud_ui
            .on
            .then(|| self.cloud_ui.repo.clone())
            .flatten()
            .or_else(|| self.cloud_ui.take_missing_repo(cx));
        self.cloud_ui.on = false;
        self.cloud_ui.missing = None;
        if let Some(repo) = wanted {
            let key = super::repo_groups::cloud_repo_key(&repo);
            let copy = self
                .projects
                .iter()
                .find(|project| {
                    project.machine.as_deref() == server && super::repo_groups::repo_key(&project.remotes) == key
                })
                .map(|project| project.id.clone());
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
        let project = self
            .projects
            .iter()
            .find(|project| project.machine.as_deref() == server)
            .map(|project| project.id.clone());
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
        let in_cloud = |project: &&crate::code::CodeProject| {
            project
                .machine
                .as_deref()
                .is_some_and(|id| self.cloud_machines.iter().any(|machine| machine.id == id))
        };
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

    /// The section chip, after the project's (board L1): the section the session goes in, or "No section", and its
    /// menu, as the session menu's Move to section page lists it (`section_pick.rs`).
    fn render_section_chip(
        &self,
        project: SharedString,
        side: Side,
        frosted: bool,
        icon_only: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.overlay.launch_menu() == Some(LaunchMenu::Section);
        let sections = self.groups.groups.sections();
        let pending = self.groups.section_pending.as_deref();
        let label = super::section_pick::chip_label(sections, pending);
        div()
            .relative()
            .min_w_0()
            .child(
                where_chip(
                    "launch-section",
                    Lucide::Rows3,
                    label.into(),
                    Some(open),
                    frosted,
                    icon_only,
                    palette,
                )
                .debug_selector(|| "launch-section".into())
                .menu_trigger(
                    open,
                    cx,
                    |this| this.overlay.launch_menu() == Some(LaunchMenu::Section),
                    |this, window, cx| this.toggle_launch_menu(LaunchMenu::Section, window, cx),
                ),
            )
            .when(open, |frame| frame.child(self.menu_side.measure_chip()))
            .when_some(motion::presence("launch-section-menu", open, cx), |frame, phase| {
                let rows = super::section_pick::choices(sections, pending, &project);
                let menu = self
                    .menu_side
                    .fit(side, self.render_section_pick_menu(rows, palette, cx));
                frame.child(menu_beside(
                    side,
                    phase.menu("launch-section-menu", drop_for(side), menu),
                ))
            })
            .into_any_element()
    }

    /// The section chip's menu: the project for no section, then the sections in a list that scrolls when long, then
    /// New section (`section_pick.rs`).
    fn render_section_pick_menu(
        &self,
        rows: Vec<super::section_pick::Choice>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use super::section_pick::{new_section_row, project_row, section_list, section_row, separator};
        let pick = |id: Option<String>| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| this.pick_new_session_section(id.clone(), cx))
        };
        let mut project = None;
        let mut sections = Vec::new();
        for choice in rows {
            match choice.id.clone() {
                None => {
                    project = Some(
                        project_row(
                            "launch-section-project".into(),
                            choice.name.into(),
                            choice.picked,
                            palette,
                        )
                        .on_click(pick(None)),
                    )
                }
                Some(id) => sections.push(
                    section_row(
                        format!("launch-section-{id}"),
                        choice.name.into(),
                        choice.picked,
                        palette,
                    )
                    .on_click(pick(Some(id))),
                ),
            }
        }
        let has_sections = !sections.is_empty();
        self.launch_box("launch-section-menu", 240., palette, cx)
            .text_size(px(super::sidebar::ROW_TEXT))
            .children(project)
            .when(has_sections, |menu| {
                menu.child(separator(palette)).child(section_list(
                    "launch-section-list".into(),
                    sections,
                    &self.groups.section_scroll,
                ))
            })
            .child(separator(palette))
            .child(
                new_section_row("launch-section-new".into(), tr("New section"), palette)
                    .on_click(cx.listener(|this, _, window, cx| this.new_section_for_new_session(window, cx))),
            )
            .into_any_element()
    }

    fn render_workspace_menu(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let rows = [
            (false, "Project folder", "Works in the project's own checkout"),
            (true, "New worktree", "A branch and folder of its own"),
        ]
        .into_iter()
        .map(|(worktree, label, hint)| {
            menu_row(
                SharedString::from(format!("launch-workspace-{worktree}")),
                label.into(),
                Some(hint.into()),
                !self.code_form.review.on && self.code_form.worktree == worktree,
                palette,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if worktree {
                    // The menu stays open on the branches to start from (`base_pick.rs`).
                    this.choose_worktree(window, cx);
                    return;
                }
                this.code_form.worktree = false;
                this.code_form.review.clear();
                this.code_form.remember();
                this.overlay.close_launch_menu();
                cx.notify();
            }))
        })
        .collect::<Vec<_>>();
        // The third choice, as the Nexus app's: someone's pull request, checked out in the reviews folder.
        let review = menu_row(
            "launch-workspace-review",
            format!("Review a {}", self.review_host().request()).into(),
            Some("Checked out in your reviews folder".into()),
            self.code_form.review.on,
            palette,
        )
        .on_click(cx.listener(|this, _, window, cx| this.choose_review(window, cx)));
        self.launch_box("launch-workspace-menu", 340., palette, cx)
            .children(rows)
            .child(review)
            .when(self.code_form.review.on, |menu| {
                menu.child(self.render_review_list(palette, cx))
            })
            .when(self.code_form.worktree && !self.code_form.review.on, |menu| {
                menu.child(self.render_base_list(palette, cx))
            })
            .into_any_element()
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

    /// The toolbar's right chip on Home: the one model chip, "[who pays] Opus 5.5 High", which opens the model panel.
    /// An agent that can't run here is a row under the models, in the panel's "not set up" fold.
    pub(super) fn render_launch_right(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let form = &self.code_form;
        let tier = self.composer.state(cx).layout.strip;
        let model: SharedString = self.launch_chip_model().into();
        // The effort has its own chip after the model, hidden for a model without effort and in a narrow box, where the
        // model panel holds it; the mode its shield after it.
        let efforts = if tier.effort { self.form_efforts() } else { Vec::new() };
        let effort: SharedString = form.effort.map_or("Default", effort_name).into();
        let org = self
            .org_scope
            .account(cx)
            .map(|account| account.org_name.clone())
            .unwrap_or_default();
        let local_provider = form.selected_provider();
        let payer = if self.is_local() {
            if self.failed_provider_draft().is_some() {
                Payer::None
            } else if local_provider.is_some() {
                Payer::Key
            } else if form.provider_selection_error().is_some()
                || form.provider_loading()
                || form.needs_local_provider()
            {
                Payer::None
            } else {
                Payer::Plan
            }
        } else {
            form.access.as_ref().map_or(Payer::Checking, |access| {
                access.payer(form.agent, form.effective_via(), &org).0
            })
        };
        let open = self.overlay.launch_menu();
        // The mark says who pays: the maker's for its plan, a key, or credits. While that is read it is a spinner, and
        // with nothing able to pay a warning. A payer picked by hand reads as bright as the model; Auto, quieter.
        let pinned = self.is_local() || form.via.is_some();
        let mark = match payer {
            Payer::Key if local_provider.is_some_and(|provider| provider.server_models.is_some()) => {
                Icon::new(Lucide::Server).size(px(14.)).into_any_element()
            }
            Payer::Key => Icon::new(Lucide::KeyRound).size(px(14.)).into_any_element(),
            Payer::Credits => Icon::new(Lucide::Wallet).size(px(14.)).into_any_element(),
            // The maker's mark sets its own colour, so Auto is shown by dimming the whole mark.
            Payer::Plan => div()
                .flex_none()
                .when(!pinned, |mark| mark.opacity(0.55))
                .child(maker_mark(harness_mark(form.agent), 14., palette))
                .into_any_element(),
            Payer::Checking => Icon::new(Lucide::LoaderCircle)
                .size(px(14.))
                .text_color(palette.icon)
                .with_animation(
                    "launch-payer-spinner",
                    Animation::new(std::time::Duration::from_millis(1000))
                        .repeat()
                        .with_max_fps(crate::motion::LOOP_FPS),
                    |icon, delta| icon.transform(Transformation::rotate(percentage(delta))),
                )
                .into_any_element(),
            // The key source with no key yet: a quiet key, never a red warning. The setup line says the rest.
            Payer::None => Icon::new(Lucide::KeyRound)
                .size(px(14.))
                .text_color(palette.faint)
                .into_any_element(),
        };
        let pay_tip = match payer {
            Payer::Key if let Some(provider) = local_provider => format!("Uses {}", provider.name),
            Payer::None if self.is_local() => "Choose a local provider".into(),
            Payer::Checking => "Checking who pays…".to_string(),
            Payer::None => super::no_key::what(&org, super::no_key::provider(form.agent)),
            _ => format!(
                "Paid by {}{}",
                payer_name(payer, form.agent, &org).unwrap_or_default(),
                if pinned { ", picked by you" } else { "" }
            ),
        };
        let tip = SharedString::from(format!("{} · {model}. {pay_tip}", label(form.agent)));
        // One chip, "[mark] Opus 5.5 High": the mark says who pays, and the chip opens the model panel, which also
        // holds who pays, the reasoning and the permissions.
        let model_open = open == Some(LaunchMenu::Model);
        // The model keeps its name at every width (`composer_strip::StripTier`); a long one truncates.
        let model_chip = toolbar_chip("launch-model", model_open, false, palette)
            .min_w_0()
            .max_w(px(200.))
            .flex_shrink(1.)
            .aria_label(tip.clone())
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .menu_trigger(
                model_open,
                cx,
                |this| this.overlay.launch_menu() == Some(LaunchMenu::Model),
                |this, window, cx| this.toggle_launch_menu(LaunchMenu::Model, window, cx),
            )
            .child(mark)
            .child(div().min_w_0().truncate().child(model))
            .child(
                Icon::new(Lucide::ChevronDown)
                    .size(px(14.))
                    .text_color(palette.faint)
                    .with_tween(
                        "launch-model-chevron",
                        if model_open { 1. } else { 0. },
                        motion::Tween::new(motion::COLLAPSE, motion::ease_out),
                        |icon, turn| icon.rotate(radians(std::f32::consts::PI * turn)),
                    ),
            );
        // Which model, how hard and how free; whose plan account is the plan chip after these (`account_chip.rs`).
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
            .when(!efforts.is_empty(), |chips| {
                let effort_open = open == Some(LaunchMenu::Effort);
                let effort_tip = SharedString::from(format!("Effort · {effort}"));
                chips.child(
                    div()
                        .relative()
                        .child(
                            super::code_dock::effort_chip(
                                "launch-effort-chip",
                                effort.clone(),
                                effort_open,
                                false,
                                Lucide::Brain,
                                palette,
                            )
                            .tooltip(move |window, cx| Tooltip::new(effort_tip.clone()).build(window, cx))
                            .menu_trigger(
                                effort_open,
                                cx,
                                |this| this.overlay.launch_menu() == Some(LaunchMenu::Effort),
                                |this, window, cx| this.toggle_launch_menu(LaunchMenu::Effort, window, cx),
                            ),
                        )
                        .when_some(
                            motion::presence("launch-effort-menu", effort_open, cx),
                            |frame, phase| {
                                let menu = self.render_launch_effort_menu(&efforts, palette, cx);
                                frame.child(menu_under_box(phase.menu("launch-effort-menu", DROP, menu), true))
                            },
                        ),
                )
            })
            .child({
                let mode_open = open == Some(LaunchMenu::Mode);
                let agent = form.agent;
                let mode = mode_for_agent(agent, Some(form.mode));
                div()
                    .relative()
                    .child(
                        super::code_dock::mode_chip(
                            "launch-mode-chip",
                            agent,
                            mode,
                            mode_open,
                            // A mode other than the default names itself while the box has room.
                            tier.where_icons,
                            false,
                            palette,
                        )
                        .menu_trigger(
                            mode_open,
                            cx,
                            |this| this.overlay.launch_menu() == Some(LaunchMenu::Mode),
                            |this, window, cx| this.toggle_launch_menu(LaunchMenu::Mode, window, cx),
                        ),
                    )
                    .when_some(motion::presence("launch-mode-menu", mode_open, cx), |frame, phase| {
                        let menu = super::code_dock::mode_menu(
                            self.launch_box("launch-mode-menu", 320., palette, cx),
                            "launch-mode",
                            agent,
                            mode,
                            None,
                            palette,
                            |row, mode| {
                                row.on_click(cx.listener(move |this, _, _, cx| {
                                    this.code_form.mode = mode;
                                    this.code_form.remember_mode();
                                    this.close_launch_menu(cx);
                                }))
                            },
                        );
                        frame.child(menu_under_box(phase.menu("launch-mode-menu", DROP, menu), true))
                    })
            })
            .into_any_element()
    }

    /// The effort chip's menu for a new session: Default, then the levels the model takes.
    fn render_launch_effort_menu(
        &self,
        efforts: &[(Effort, &'static str)],
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self.code_form.effort;
        self.launch_box("launch-effort-menu", 240., palette, cx)
            .child(menu_label("Effort", palette))
            .child(
                menu_row(
                    "launch-effort-default",
                    "Default".into(),
                    None,
                    current.is_none(),
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| this.pick_launch_effort(None, cx))),
            )
            .children(efforts.iter().map(|&(effort, _)| {
                menu_row(
                    SharedString::from(format!("launch-effort-{}", effort.as_str())),
                    effort_name(effort).into(),
                    None,
                    current == Some(effort),
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.pick_launch_effort(Some(effort), cx)))
            }))
            .into_any_element()
    }

    /// An effort picked for the new session, kept with its model as the panel keeps it.
    fn pick_launch_effort(&mut self, effort: Option<Effort>, cx: &mut Context<Self>) {
        self.code_form.effort = effort;
        self.code_form.remember_model();
        self.close_launch_menu(cx);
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
        if self.chat_picker() && agent == SessionAgent::Nexus {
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
                !self.is_local()
                    || local_plan_agent(*agent)
                    || session_pick.as_ref().is_some_and(|(current, _)| current == agent)
                    || self
                        .code_form
                        .providers
                        .iter()
                        .any(|choice| choice.agents.contains(agent))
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

    /// The catalogs `agent` lists under the picker, one per group.
    fn picker_catalogs(&self, agent: SessionAgent) -> Vec<super::code_picker::Catalog<SessionAgent>> {
        use super::code_picker::{Catalog, Model, with_auto};
        use crate::agents::modes::takes_auto;
        let installed = self.picker_agent_installed(agent);
        let auto = self.session_pick().is_none() && self.account_gateway().is_some() && takes_auto(agent);
        self.agent_groups(agent)
            .into_iter()
            .map(|group| Catalog {
                agent,
                source: group.source,
                name: label(agent).to_string(),
                installed,
                default_name: group.default,
                models: with_auto(
                    auto,
                    super::model_menu::listed_models(&group.models)
                        .into_iter()
                        .map(|model| Model {
                            id: model.id,
                            name: model.name,
                        })
                        .collect(),
                ),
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
            .filter(|agent| agent.coding().is_none())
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
        // Gateway's models the organization blocks stay listed, locked, wherever the panel lists Gateway's catalog.
        let blocked_harness = if plain {
            None
        } else {
            self.launch_picker_catalog()
                .into_iter()
                .map(|catalog| catalog.agent)
                .find(|&agent| self.opencode_on_gateway(agent))
        };
        let blocked: Vec<crate::model::ModelChoice> = if !panel.calm && (plain || blocked_harness.is_some()) {
            super::blocked_models::blocked_models(&self.models, query)
                .into_iter()
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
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
        if !self.select_launch_row(row) {
            return;
        }
        self.refresh_auto_route(cx);
        // Another agent may read its plan on demand (`plan_probe.rs`).
        self.probe_plans_in_view(cx);
        self.overlay.close_launch_menu();
        self.focus_composer(window, cx);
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

    /// Pick a row of the model menu: for the open session when its chip opened it, else for the new session.
    pub(super) fn pick_model_row(&mut self, row: LaunchRow, window: &mut Window, cx: &mut Context<Self>) {
        let open =
            self.overlay.launch_menu() == Some(LaunchMenu::Model) || self.dock_menu_is(super::code_dock::Menu::Model);
        if !open || !self.can_pick_launch_row(&row) || !self.launch_rows(cx).contains(&row) {
            return;
        }
        if matches!(self.view, View::Chat) {
            self.pick_chat_row(row, window, cx);
            return;
        }
        if let Some((agent, _)) = self.session_pick() {
            if agent != row.agent {
                self.request_agent_switch(row, None, cx);
                return;
            }
            self.update_session(Some(row.model), None, None, cx);
            self.close_dock_menu(cx);
            self.focus_composer(window, cx);
        } else {
            self.pick_launch_row(row, window, cx);
        }
    }

    /// Open the model menu's search empty and focused, with the cursor on the picked row.
    pub(super) fn prepare_model_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.view, View::Code(_)) {
            self.refresh_picker_harness(cx);
        }
        self.reset_model_search(window, cx);
        self.composer.edit(cx, |composer, _| composer.picker.browse = false);
        let (agent, model) = self.picked_pair();
        let server_models = self.session_pick().is_none() && self.code_form.server_models().is_some();
        let picked = LaunchRow {
            agent,
            model: if server_models {
                None
            } else {
                self.listed_pick(agent, model.as_deref())
            },
        };
        let cursor = self.launch_rows(cx).iter().position(|row| *row == picked).unwrap_or(0);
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
        let tip = match (pinned, self.code_form.pins_full()) {
            (true, _) => "Unpin",
            (false, true) => "Pinned holds 9 models. Unpin one to add another.",
            (false, false) => "Pin",
        };
        div()
            .id("launch-detail-pin")
            .flex_none()
            .p(px(5.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|style| menu_item_hover(style, palette))
            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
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
            return v_flex()
                .id("launch-model-status")
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.dismiss_code_model_menu(window, cx);
                }))
                .w(px(model_panel_width(self.window_width())))
                .p(px(16.))
                .text_sm()
                .text_color(palette.muted)
                .child(
                    self.picker_harness_error()
                        .unwrap_or("Checking agents and models…")
                        .to_string(),
                )
                .into_any_element();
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
        let enter = match at_missing {
            Some(super::missing_agents::MissingRow::Fold(_)) if self.code_form.missing_open => "↵ close",
            Some(super::missing_agents::MissingRow::Fold(_)) => "↵ open",
            Some(super::missing_agents::MissingRow::Agent(_)) => "↵ install",
            None => "↵ pick",
        };
        let keys = h_flex()
            .flex_none()
            .h(px(28.))
            .px(px(12.))
            .gap(px(10.))
            .border_t_1()
            .border_color(palette.border)
            .text_size(px(11.))
            .text_color(palette.faint)
            .child("↑↓ move")
            .child(enter)
            .when(session.is_none(), |keys| {
                keys.child(if cfg!(target_os = "macos") {
                    "⌘↵ pin"
                } else {
                    "Ctrl+↵ pin"
                })
            })
            .child("esc close");
        let detail = match launch.panel.rows.get(self.composer.state(cx).picker.cursor) {
            Some(row) if plain => Some(self.render_gateway_detail(row.clone(), palette, cx)),
            Some(row) => Some(self.render_model_detail(row.clone(), session.is_some(), palette, cx)),
            None => at_missing.map(|row| self.render_missing_detail(row, palette, cx)),
        };

        v_flex()
            .id("launch-model-menu")
            .occlude()
            .w(px(model_panel_width(self.window_width())))
            .h(px(LAUNCH_BODY))
            .rounded(px(12.))
            .bg(palette.menu)
            // Over the art, the panel is frosted glass, as the other menus.
            .when(self.frosted(cx), |menu| {
                menu.relative().bg(transparent_black()).child(super::backdrop::frost(
                    12.,
                    palette.solid().menu.opacity(0.8),
                    None,
                ))
            })
            .shadow(palette.pop_shadow(palette.pop_ring()))
            .overflow_hidden()
            .text_color(palette.foreground)
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                this.dismiss_code_model_menu(window, cx);
            }))
            .child(
                h_flex()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .items_start()
                    .child(
                        v_flex()
                            .w(px(232.))
                            .flex_none()
                            .h_full()
                            .border_r_1()
                            .border_color(palette.border)
                            .child(
                                h_flex()
                                    .flex_none()
                                    .h(px(38.))
                                    .px(px(12.))
                                    .gap(px(8.))
                                    .border_b_1()
                                    .border_color(palette.border)
                                    .child(Icon::new(Lucide::Search).size(px(14.)).text_color(palette.faint))
                                    .child(
                                        div().flex_1().text_size(px(13.)).child(
                                            Input::new(&self.composer.state(cx).picker.search).appearance(false),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_h(px(0.))
                                    .p(px(6.))
                                    .debug_selector(|| "launch-model-list".into())
                                    .child(list)
                                    .child(bottom_fade(palette.menu)),
                            )
                            .child(keys),
                    )
                    .child(
                        v_flex()
                            .id("launch-model-detail")
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .overflow_y_scroll()
                            .children(detail),
                    ),
            )
            // Its caller draws it through `motion::presence`, which plays the entrance and the exit.
            .into_any_element()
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
        use super::code_picker::{Heading, PanelItem};
        let heading = |text: SharedString| {
            div()
                .flex_none()
                .w_full()
                .px(px(8.))
                .pt(px(8.))
                .pb(px(4.))
                .text_size(px(11.5))
                .text_color(palette.faint)
                .child(text)
                .into_any_element()
        };
        match item {
            PanelItem::Empty => div()
                .w_full()
                .px(px(12.))
                .py(px(28.))
                .text_center()
                .text_size(px(13.))
                .text_color(palette.muted)
                .child(if launch.searching {
                    "No model matches."
                } else if launch.plain {
                    "Loading models…"
                } else {
                    "No agent is installed here."
                })
                .into_any_element(),
            PanelItem::Heading(Heading::Auto) => heading("Auto".into()),
            PanelItem::Heading(Heading::Pinned) => heading("Pinned".into()),
            PanelItem::Heading(Heading::Source(source)) => heading(source.heading().into()),
            PanelItem::PinnedNote => div()
                .w_full()
                .px(px(8.))
                .pb(px(6.))
                .text_size(px(12.))
                .text_color(palette.faint)
                .child("Pin a model to keep it here, with a digit to pick it.")
                .into_any_element(),
            PanelItem::AutoAgent => self.render_auto_any_row(palette),
            PanelItem::Model(ix) => self.render_model_row(ix, launch, palette, cx),
            PanelItem::MoreModels => self.render_more_models_row(launch.panel.rows.len(), palette, cx),
            PanelItem::Gap => div().flex_none().h(px(6.)).into_any_element(),
            PanelItem::Missing(ix) => match launch.missing.get(ix).copied() {
                Some(row) => {
                    let first = launch.panel.rows.len();
                    self.render_missing_row(&launch.missing_view, row, first + ix, palette, cx)
                }
                None => div().into_any_element(),
            },
            PanelItem::MissingSettings => self.render_missing_settings(palette, cx),
            PanelItem::Blocked(ix) => match launch.blocked.get(ix) {
                Some(model) => {
                    let fixer = self.fixer(cx);
                    super::blocked_models::render_blocked_model(
                        model,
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

    /// "Auto · any agent": one row above the agents, for a new session with two or more agents Auto routes.
    fn render_auto_any_row(&self, palette: Palette) -> AnyElement {
        let picked = self.code_form.auto_any;
        h_flex()
            .id("launch-auto-any")
            .flex_none()
            .w_full()
            .h(px(28.))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(7.))
            .cursor_pointer()
            .text_size(px(13.))
            .hover(|style| super::code_dock::menu_item_hover(style, palette))
            .on_click(self.composer.ask(super::composer::ComposerEvent::PickAnyAgent))
            .child(Icon::new(Lucide::Sparkles).size(px(13.)).text_color(palette.icon))
            .child(div().flex_1().min_w(px(0.)).truncate().child("Auto · any agent"))
            .child(digit_badge("0", palette))
            .child(div().w(px(14.)).flex_none().when(picked, |slot| {
                slot.child(Icon::new(Lucide::Check).size(px(13.)).text_color(palette.foreground))
            }))
            .into_any_element()
    }

    /// "More models", the calm panel's foot, after its `rows`: the cursor is on it and a click browses every model.
    fn render_more_models_row(&self, rows: usize, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let cursor = self.composer.state(cx).picker.cursor == rows;
        h_flex()
            .id("launch-all-models")
            .flex_none()
            .w_full()
            .h(px(28.))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(7.))
            .cursor_pointer()
            .text_size(px(13.))
            .text_color(palette.muted)
            .when(cursor, |item| item.bg(palette.menu_hover))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.composer.state(cx).picker.cursor != rows {
                    this.composer.edit(cx, |composer, _| composer.picker.cursor = rows);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(|this, _, _, cx| this.browse_all_models(cx)))
            .child(Icon::new(Lucide::LayoutGrid).size(px(13.)).text_color(palette.icon))
            .child(div().flex_1().child("More models"))
            .child(Icon::new(Lucide::ChevronRight).size(px(13.)).text_color(palette.faint))
            .into_any_element()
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
        let cursor = ix == self.composer.state(cx).picker.cursor;
        let picked = launch.picked.get(&row.agent).and_then(|model| model.as_deref());
        let picked = self.launch_row_picked_in(row, launch.session.as_ref(), picked);
        // Pinned rows list only with an empty search, where the bare digit picks (Mod+digit does too).
        let shortcut = favorite
            .then_some(ix)
            .filter(|ix| *ix < PINNED_MAX)
            .map(|ix| (ix + 1).to_string());
        let pick_row = row.clone();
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
        let tip = SharedString::from(match &runs_by {
            Some(agent) => format!("{name} · {agent}"),
            None => name.clone(),
        });
        h_flex()
            .id(("launch-row", ix))
            .debug_selector(move || format!("launch-row-{ix}"))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .flex_none()
            .w_full()
            .h(px(28.))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(7.))
            .cursor_pointer()
            .text_size(px(13.))
            .when(cursor, |item| item.bg(palette.menu_hover))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.composer.state(cx).picker.cursor != ix {
                    this.composer.edit(cx, |composer, _| composer.picker.cursor = ix);
                    cx.notify();
                }
            }))
            .on_click(self.composer.ask(super::composer::ComposerEvent::PickModel(pick_row)))
            .when_some(maker, |item, maker| item.child(maker_mark(&maker, 13., palette)))
            .child(div().flex_1().min_w(px(0.)).truncate().child(name))
            .when_some(runs_by, |item, agent| {
                item.child(
                    div()
                        .flex_none()
                        .text_size(px(11.5))
                        .text_color(palette.faint)
                        .child(agent),
                )
            })
            .when_some(shortcut, |item, shortcut| item.child(digit_badge(&shortcut, palette)))
            .child(div().w(px(14.)).flex_none().when(picked, |slot| {
                slot.child(Icon::new(Lucide::Check).size(px(13.)).text_color(palette.foreground))
            }))
            .into_any_element()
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

    /// The model panel's right pane for the highlighted row. A control on a row that is not picked picks it first,
    /// and the panel stays open.
    fn render_model_detail(&self, row: LaunchRow, in_session: bool, palette: Palette, cx: &mut Context<Self>) -> Div {
        let form = &self.code_form;
        let picked = self.launch_row_picked(&row, self.session_pick().as_ref());
        let session = self.code_session().filter(|_| in_session);
        let values = session.map(|session| session.picker_values());
        let section = |name: &'static str| div().text_size(px(11.5)).text_color(palette.faint).child(name);
        let segment = |id: SharedString, content: AnyElement, on: bool, enabled: bool| {
            h_flex()
                .id(id)
                .flex_1()
                .min_w(px(0.))
                .h(px(26.))
                .px(px(8.))
                .justify_center()
                .rounded(px(6.))
                .text_size(px(12.5))
                .when(on, |button| button.bg(palette.selected).text_color(palette.foreground))
                .when(!on, |button| button.text_color(palette.muted))
                .map(|button| {
                    if enabled {
                        button
                            .cursor_pointer()
                            .when(!on, |button| button.hover(|style| menu_item_hover(style, palette)))
                    } else {
                        button.opacity(0.45)
                    }
                })
                .child(content)
        };
        let track = || h_flex().p(px(2.)).gap(px(2.)).rounded(px(8.)).bg(palette.hover);

        // The head shows the agent's mark, the model's name and its pin.
        let head = h_flex()
            .gap(px(10.))
            .child(
                div()
                    .flex_none()
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .bg(palette.raised)
                    .child(maker_mark(harness_mark(row.agent), 16., palette)),
            )
            .child({
                let name = SharedString::from(self.row_name(&row));
                let tip = name.clone();
                div()
                    .id("launch-detail-name")
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(name)
            })
            .when(!in_session, |head| {
                head.child(self.pin_button(row.clone(), palette, cx))
            });
        let mut pane = v_flex().p(px(14.)).gap(px(12.)).child(head);
        if row.model.is_none() {
            pane = pane.child(
                div()
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(format!("Uses {}'s configured model.", label(row.agent))),
            );
        }

        if !in_session && self.is_local() {
            let choices = form
                .providers
                .iter()
                .filter(|provider| provider.agents.contains(&row.agent));
            if choices.clone().next().is_some() {
                let mut providers = v_flex().gap(px(6.)).child(section("Local provider"));
                for choice in choices {
                    let id = choice.id.clone();
                    let row = row.clone();
                    providers = providers.child(
                        segment(
                            SharedString::from(id.as_str().to_string()).into(),
                            choice.name.clone().into_any_element(),
                            form.provider.as_ref() == Some(&id),
                            true,
                        )
                        .map(|control| super::first_connection::focusable_connection_control(control, palette.strong))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if (this.code_form.provider.as_ref() != Some(&id) || this.failed_provider_draft().is_some())
                                && this.select_launch_row(row.clone())
                            {
                                this.clear_failed_provider_draft();
                                this.code_form.pick_local_provider(id.clone());
                            }
                            cx.notify();
                        })),
                    );
                    if form.provider.as_ref() == Some(&choice.id)
                        && let Some(models) = &choice.server_models
                    {
                        for model in models {
                            let model = model.clone();
                            providers = providers.child(
                                segment(
                                    SharedString::from(format!("server-model-{model}")).into(),
                                    model.clone().into_any_element(),
                                    form.selected_server_model() == Some(model.as_str()),
                                    true,
                                )
                                .map(|control| {
                                    super::first_connection::focusable_connection_control(control, palette.strong)
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let catalog = this.agent_catalog(this.code_form.agent);
                                    this.code_form.pick_server_model(&model, &catalog);
                                    cx.notify();
                                })),
                            );
                        }
                    }
                }
                pane = pane.child(providers);
            }
        }

        if !in_session && self.is_local() && local_plan_agent(row.agent) {
            let row = row.clone();
            pane = pane.child(
                v_flex().gap(px(6.)).child(section("CLI subscription")).child(
                    segment(
                        "launch-local-plan".into(),
                        plan_payer_label(row.agent).into_any_element(),
                        form.agent == row.agent && form.provider.is_none(),
                        true,
                    )
                    .map(|control| super::first_connection::focusable_connection_control(control, palette.strong))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.select_launch_row(row.clone()) {
                            this.clear_failed_provider_draft();
                            this.code_form.pick_plan(row.agent);
                        }
                        cx.notify();
                    })),
                ),
            );
        } else if !in_session && !self.is_local() {
            pane = pane.child(self.render_who_pays(&row, palette, cx));
        }

        // Reasoning: Default and the model's own levels.
        let efforts = self.row_efforts(row.agent, row.model.as_deref());
        if !efforts.is_empty() {
            let current = match (&values, picked) {
                (Some(values), true) => values.effort,
                (Some(values), false) => self.panel_session_effort(&row, values.effort),
                (None, _) => self.launch_row_effort(&row),
            };
            let buttons = std::iter::once((None, "Default"))
                .chain(efforts.iter().map(|&(effort, name)| (Some(effort), name)))
                .map(|(effort, name)| {
                    let row = row.clone();
                    segment(
                        SharedString::from(format!("launch-effort-{}", effort.map_or("default", Effort::as_str))),
                        name.into_any_element(),
                        current == effort,
                        true,
                    )
                    // Each level keeps its word whole: on a narrow pane the track wraps.
                    .flex_none()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if in_session && this.session_pick().is_some_and(|(agent, _)| agent != row.agent) {
                            this.request_agent_switch(row.clone(), effort, cx);
                        } else if in_session {
                            let (model, effort, mode) = this.panel_session_update(&row, PanelPick::Effort(effort));
                            this.update_session_from_panel(model, effort, mode, cx);
                        } else {
                            this.select_launch_options_row(row.clone());
                            this.code_form.effort = effort;
                            if this.code_form.server_models().is_none() {
                                this.code_form.remember_model();
                            }
                            cx.notify();
                        }
                    }))
                });
            pane = pane.child(
                v_flex()
                    .gap(px(6.))
                    .child(section("Reasoning"))
                    .child(track().flex_wrap().children(buttons)),
            );
        }

        // Speed: an open session's fast mode, on a model that has one (`effort::has_fast`).
        if let Some(session) = self
            .code_session()
            .filter(|session| in_session && session.agent == row.agent)
            && super::code_dock::effort::has_fast(
                row.agent,
                session.via,
                &self.agent_catalog(row.agent),
                row.model.as_deref(),
            )
        {
            let fast = session.fast_shown();
            let off = session
                .connection
                .as_ref()
                .and_then(|connection| connection.fast_off.as_deref());
            let hint = super::code_dock::fast_hint(row.agent, fast.then_some(off).flatten());
            let buttons = [(false, "Standard"), (true, "Fast")].map(|(on, name)| {
                let row = row.clone();
                segment(
                    SharedString::from(if on {
                        "launch-speed-fast"
                    } else {
                        "launch-speed-standard"
                    }),
                    h_flex()
                        .gap(px(4.))
                        .when(on, |content| content.child(Icon::new(Lucide::Zap).size(px(14.))))
                        .child(name)
                        .into_any_element(),
                    fast == on,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.pick_panel_fast(&row, on, cx)))
            });
            pane = pane.child(
                v_flex()
                    .gap(px(6.))
                    .child(section("Speed"))
                    .child(track().children(buttons))
                    .child(div().text_size(px(12.)).text_color(palette.faint).child(hint)),
            );
        }

        // Permissions: one icon per mode, and the picked one's name and meaning under them.
        let mode_agent = session.map_or(row.agent, |session| session.agent);
        let started = session.and_then(|session| session.started_mode);
        let behavior = nexus_workbench::harness::harness(mode_agent);
        let mode = values.as_ref().map_or(form.mode, |values| values.mode);
        let mode = mode_for_agent(mode_agent, Some(mode));
        let buttons = MODES
            .iter()
            .filter(|(each, ..)| behavior.offered_modes().contains(each))
            .map(|&(each, ..)| {
                let (name, _) = crate::agents::modes::mode_words(mode_agent, each);
                let hint = super::code_dock::mode_restart_hint(mode_agent, started, each)
                    .map_or_else(|| SharedString::from(name), SharedString::from);
                let on = mode == each;
                segment(
                    SharedString::from(format!("launch-mode-{}", each.as_str())),
                    Icon::new(mode_icon(each))
                        .size(px(15.))
                        .text_color(if on { palette.foreground } else { palette.muted })
                        .into_any_element(),
                    on,
                    true,
                )
                .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                .on_click({
                    let row = row.clone();
                    cx.listener(move |this, _, _, cx| this.pick_panel_mode(row.clone(), each, cx))
                })
            });
        let (mode_name, mode_hint) = crate::agents::modes::mode_words(mode_agent, mode);
        pane.child(
            v_flex()
                .gap(px(6.))
                .child(section("Permissions"))
                .child(track().children(buttons))
                .child(
                    h_flex()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .child(div().flex_none().child(mode_name))
                        .child(div().min_w(px(0.)).text_color(palette.faint).child(mode_hint)),
                ),
        )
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

    /// A Speed pick in an open session's model panel. Fast mode belongs to a model that has it, so on a row that is not
    /// the session's model it moves the session there too, as Reasoning does. The panel stays open.
    fn pick_panel_fast(&mut self, row: &LaunchRow, on: bool, cx: &mut Context<Self>) {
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
        let mut sessions: Vec<_> = self
            .projects
            .iter()
            .flat_map(|project| {
                project
                    .sessions
                    .iter()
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

/// The usage gauge's parts (`Workspace::usage_parts`): the donut (or the Gateway's gauge), the 5-hour number, and the
/// hover that names each limit.
pub(super) struct UsageParts {
    pub mark: AnyElement,
    pub text: Option<String>,
    pub hint: String,
}

/// A chip of the where line: an icon, a value and, when it opens a menu, a chevron. The label truncates, its tooltip has it whole.
fn context_chip(
    id: &'static str,
    icon: Lucide,
    label: SharedString,
    open: Option<bool>,
    frosted: bool,
    palette: Palette,
) -> Stateful<Div> {
    where_chip(id, icon, label, open, frosted, false, palette)
}

/// A where-line chip that, `icon_only`, keeps just its icon in a 28px square: a narrow strip's section and machine
/// (`composer_strip::StripTier`). Its tooltip still names it.
fn where_chip(
    id: &'static str,
    icon: Lucide,
    label: SharedString,
    open: Option<bool>,
    frosted: bool,
    icon_only: bool,
    palette: Palette,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .relative()
        .when(frosted, |chip| {
            chip.child(super::backdrop::frost(
                6.,
                palette.solid().raised.opacity(0.6),
                Some(palette.solid().border),
            ))
        })
        .map(|chip| {
            if icon_only {
                chip.flex_none().w(px(28.)).justify_center()
            } else {
                chip.flex_shrink(1.).min_w_0().max_w(px(240.)).px(px(8.))
            }
        })
        .h(px(28.))
        .gap(px(6.))
        .rounded(px(6.))
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(palette.muted)
        .when(open == Some(true), |chip| chip.bg(palette.hover))
        .child(glyph(icon, palette.muted).size(px(14.)))
        .role(if open.is_some() || id == "launch-repo" {
            Role::Button
        } else {
            Role::Label
        })
        .aria_label(label.clone())
        .tooltip({
            let label = label.clone();
            move |window, cx| Tooltip::new(label.clone()).build(window, cx)
        })
        .when(!icon_only, |chip| chip.child(div().min_w_0().truncate().child(label)))
        .when(open.is_some(), |chip| {
            chip.cursor_pointer().hover(|style| style.bg(palette.hover))
        })
        .when_some(open.filter(|_| !icon_only), |chip, open| {
            chip.child(
                // The chevron turns over while the menu is open, as the chat composer's model chip's.
                Icon::new(Lucide::ChevronDown)
                    .size(px(14.))
                    .text_color(palette.faint)
                    .with_tween(
                        SharedString::from(format!("{id}-chevron")),
                        if open { 1. } else { 0. },
                        motion::Tween::new(motion::COLLAPSE, motion::ease_out),
                        |icon, turn| icon.rotate(radians(std::f32::consts::PI * turn)),
                    ),
            )
        })
}

/// A where-line menu beside its 28px chip, above everything: under it, or over it when `side` says so
/// (`menu_side.rs`).
fn menu_beside(side: Side, menu: impl IntoElement) -> impl IntoElement {
    let gap = px(super::menu_side::GAP);
    let (top, anchor, offset) = if side.above {
        (px(0.), Anchor::BottomLeft, -gap)
    } else {
        (px(28.), Anchor::TopLeft, gap)
    };
    div().absolute().left_0().top(top).child(
        deferred(
            anchored()
                .anchor(anchor)
                .offset(point(px(0.), offset))
                .snap_to_window_with_margin(px(super::menu_side::MARGIN))
                .child(menu),
        )
        .with_priority(1),
    )
}

/// How far a menu travels as it opens: away from its chip, so down under it and up over it.
fn drop_for(side: Side) -> f32 {
    if side.above { -DROP } else { DROP }
}

/// The limit the donut shows: the plan's 5-hour limit, else the tightest one the session's `model` works against. None
/// when the plan cannot be read, as [`nexus_workbench::allowance::limiting_for`] decides.
fn five_hour<'a>(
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
fn usage_hint(source: nexus_workbench::allowance::Source, read: PlanRead<'_>, now: i64) -> String {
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

/// The donut: the share used as an arc over a full track, 2px thick. Low, the arc is the billing amber. Hollow (no
/// arc) when nothing was read or nothing is used. The Overview's Context fact uses it as its gauge.
pub(in crate::workspace) fn usage_donut(used: Option<i64>, low: bool, palette: Palette) -> impl IntoElement {
    let arc = if low { palette.warning } else { palette.muted };
    gpui_kit::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let radius = 5.5_f32;
            for (fraction, color) in [(1., palette.border), (used.unwrap_or(0) as f32 / 100., arc)] {
                if fraction <= 0. {
                    continue;
                }
                let mut path = gpui_kit::PathBuilder::stroke(px(2.));
                for step in 0..=100 {
                    let angle = -std::f32::consts::FRAC_PI_2 + fraction * std::f32::consts::TAU * step as f32 / 100.;
                    let point =
                        gpui_kit::point(center.x + px(radius * angle.cos()), center.y + px(radius * angle.sin()));
                    if step == 0 {
                        path.move_to(point);
                    } else {
                        path.line_to(point);
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .size(px(14.))
    // A crowded toolbar row would shrink its width and clip the ring's sides.
    .flex_none()
}

/// A one-row note under the where line (a link that found no project, or the Nexus app owning Code sessions), its
/// text on the chips' icon column, with an optional action at the right.
fn home_note(note: SharedString, action: Option<AnyElement>, palette: Palette) -> impl IntoElement {
    h_flex()
        .mt(px(16.))
        .h(px(28.))
        .pl(px(12.))
        .pr(px(4.))
        .gap(px(8.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(palette.muted)
                .child(note),
        )
        .children(action)
}

/// A chip in the composer's toolbar: 28 tall, the 14 icon and 13 text, `menu-hover` while hovered or open. `icon_only`
/// makes it a 28 square (narrow panes, or a chip with no words).
pub(super) fn toolbar_chip(id: &'static str, open: bool, icon_only: bool, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .role(Role::Button)
        .flex_none()
        .h(px(28.))
        .gap(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(palette.foreground)
        .map(|chip| {
            if icon_only {
                chip.w(px(28.)).justify_center()
            } else {
                chip.px(px(8.))
            }
        })
        .hover(|style| style.bg(palette.menu_hover))
        .when(open, |chip| chip.bg(palette.menu_hover))
}

/// The model panel by its chip: under a new session's box, or over an open session's, docked at the window's foot.
pub(super) fn menu_by_chip(menu: AnyElement, below: bool) -> AnyElement {
    if below {
        return menu_under_box(menu, true).into_any_element();
    }
    div()
        .absolute()
        .top_0()
        .left_0()
        .child(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .offset(point(px(0.), px(-8.)))
                    .snap_to_window_with_margin(px(12.))
                    .child(menu),
            )
            .with_priority(1),
        )
        .into_any_element()
}

/// A menu opened from a launch chip in the composer's strip, under the box (`composer_strip.rs`): 8px under the chip,
/// left- or right-aligned to it.
pub(super) fn menu_under_box(menu: AnyElement, right: bool) -> impl IntoElement {
    let corner = div().absolute().top(px(28.));
    let corner = if right { corner.right_0() } else { corner.left_0() };
    corner.child(
        deferred(
            anchored()
                .anchor(if right { Anchor::TopRight } else { Anchor::TopLeft })
                // A classic box's toolbar sits 10px over its foot: its menus drop 8px under the box.
                .offset(point(
                    px(0.),
                    px(if crate::paths::minimal_composer() { 8. } else { 18. }),
                ))
                .snap_to_window_with_margin(px(8.))
                .child(menu),
        )
        .with_priority(1),
    )
}

/// An effort's word in the chip and the picker ("XHigh" reads "Extra high", no thinking reads "Off").
fn effort_name(effort: Effort) -> &'static str {
    match effort {
        Effort::Disabled => "Off",
        Effort::Xhigh => "Extra high",
        _ => EFFORTS
            .iter()
            .find(|(level, _)| *level == effort)
            .map_or("Default", |(_, name)| *name),
    }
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

fn plan_payer_label(agent: SessionAgent) -> String {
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

/// The Cloud row's hint in "Runs on".
const CLOUD_HINT: &str = "A machine of its own. Keeps running when you close the laptop";

/// Why Cloud is greyed in "Runs on": the line Settings › Cloud shows (`words::unavailable_line`) when the cloud account
/// says cloud machines are unavailable. None while the account is not read or its read failed: Cloud stays enabled, and
/// picking it shows the setup card with its fix (Try again, Sign in).
pub(super) fn cloud_closed(account: Option<&Result<crate::cloud::CloudAccount, SharedString>>) -> Option<&'static str> {
    match account? {
        Ok(account) if !account.availability.available => Some(crate::cloud::words::unavailable_line(
            account.availability.reason.as_deref(),
        )),
        _ => None,
    }
}

/// The quiet line under the greyed Cloud row: an info icon and muted text, as the project's cloud default row has it.
fn cloud_closed_note(reason: &'static str, palette: Palette) -> impl IntoElement {
    h_flex()
        .debug_selector(|| "launch-machine-cloud-reason".into())
        .items_start()
        .gap(px(8.))
        .px(px(10.))
        .pt(px(4.))
        .pb(px(6.))
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(palette.muted)
        .child(
            div()
                .flex_none()
                .pt(px(1.5))
                .child(Icon::new(Lucide::Info).size(px(14.)).text_color(palette.icon)),
        )
        .child(div().flex_1().min_w(px(0.)).child(reason))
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

    #[cfg(feature = "grok")]
    #[test]
    fn the_model_panel_fits_a_narrow_window() {
        assert_eq!(model_panel_width(0.), PANEL_WIDTH, "before the first frame");
        assert_eq!(model_panel_width(1280.), PANEL_WIDTH);
        assert_eq!(model_panel_width(440.), 424., "the Ask Nexus panel");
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
            project_pick(Some("a"), &[project("a"), project("b")]).as_deref(),
            Some("a")
        );
        assert_eq!(project_pick(Some("old"), &[]), None);
        assert_eq!(
            project_pick(Some("old"), &[project("x"), project("y")]).as_deref(),
            Some("x")
        );
        assert_eq!(project_pick(None, &[project("x")]).as_deref(), Some("x"));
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

#[cfg(test)]
mod donut_tests {
    use super::{Palette, usage_donut};
    // `gpui_kit::*` brings a `test` attribute of its own: the standard one is named, so `#[gpui_kit::test]` expands.
    use core::prelude::v1::test;
    use gpui_kit::prelude::*;
    use gpui_kit::*;

    /// A toolbar row too narrow for its children: the donut, then a wide neighbour.
    struct Crowded;

    impl Render for Crowded {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let palette = Palette::for_choice(crate::palette::ThemeChoice::Dark, WindowAppearance::Dark);
            div()
                .flex()
                .w(px(40.))
                .child(usage_donut(Some(93), false, palette))
                .child(div().debug_selector(|| "after-donut".into()).w(px(200.)).h(px(10.)))
        }
    }

    #[gpui_kit::test]
    fn donut_keeps_its_width_in_a_crowded_row(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Crowded);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let after = cx.debug_bounds("after-donut").expect("the neighbour is drawn");
        assert_eq!(after.left(), px(14.), "the donut shrank below 14px");
    }
}
