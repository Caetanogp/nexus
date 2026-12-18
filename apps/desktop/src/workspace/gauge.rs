//! The composer's gauge (design page "Who pays lives in the gauge"): the payer's mark and what is left, and its popover
//! with who pays, what the payer pays with, and the links. Home shows it always, so who pays can change before a
//! start (rule M2); an open session shows it while its plan or budget can be read, and its Who pays is a fact.
//!
//! The popover is the shared part `nexus_desktop_ui::gauge_popover`: this file works out its [`GaugeLook`]. It opens
//! and closes with the menu motion (`motion::presence` and `Phase::menu`). It also reads and picks the open session's
//! plan accounts, here or on Cloud. While a plan pays, a person signed in to Nexus sees their Nexus budget under it
//! (`usage_meter::Parts`).

use std::collections::HashMap;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::gauge_popover::{
    BodyKind, BudgetCard, GaugeBody, GaugeLink, GaugeLook, Payer as GaugePayer, RowAction, RowExtra, WhoPays, body_for,
    click, gauge_mark, gauge_popover, mark_for,
};
use nexus_workbench::allowance::Source;
use nexus_workbench::event::Via;
use nexus_workbench::harness::harness;
use nexus_workbench::plans::PlanUsage;

use super::code_dock::menu_box;
use super::code_title::code_meter::share;
use super::new_code::plan_payer_label;
use super::overlay::{Overlay, OverlaySlot as _};
use super::usage_meter::{Parts, PlanRead, parts, plan_body};
use super::{MenuTrigger, SettingsSection, View, Workspace, menu_item_hover};
use super::{account_chip, cloud_accounts, gauge_look, nexus_budget, session_accounts};
use crate::motion;
use crate::pages::PageId;
use crate::palette::Palette;
use crate::ui::format::{compact_caps, usd_rounded_cents};
use crate::ui::tooltip::Tip as _;

/// Wide enough for a long work email beside its plan, and two meters under it.
const WIDTH: f32 = 320.;

/// How far the popover travels as it opens: up, rising from a gauge under it; down, dropping from one over it.
const RISE: f32 = 4.;

/// The popover's own state.
#[derive(Default)]
pub(super) struct GaugeState {
    /// The Who pays select is open.
    pub select_open: bool,
    /// Usage details is open: the account rows give way to every limit of the login new sessions start on.
    details: bool,
    /// The login whose banked reset waits for its second press (rule M11).
    confirm_reset: Option<String>,
    /// A banked reset is being spent.
    resetting: bool,
    /// The try of a reset that got no answer, by login: pressing again sends the same one, so a retry can't spend two.
    attempts: HashMap<String, String>,
}

/// A login's key for its banked resets.
fn reset_key(plan: &PlanUsage) -> String {
    format!("{:?}/{}", plan.agent, plan.account.as_deref().unwrap_or_default())
}

/// A small line in the popover, such as what a cloud session's rows mean.
fn quiet(text: impl Into<SharedString>, palette: Palette) -> AnyElement {
    div()
        .px(px(10.))
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(palette.muted)
        .child(text.into())
        .into_any_element()
}

/// "Usage details" under the account rows: the popover shows every limit of the login new sessions start on, as the
/// account menu's row opened the usage popover before the gauge.
fn usage_details_row(palette: Palette, cx: &mut Context<Workspace>) -> AnyElement {
    h_flex()
        .id("launch-account-usage")
        .debug_selector(|| "launch-account-usage".into())
        .w_full()
        .min_h(px(28.))
        .px(px(10.))
        .py(px(6.))
        .rounded(px(8.))
        .text_size(px(13.5))
        .cursor_pointer()
        .hover(|style| menu_item_hover(style, palette))
        .child("Usage details")
        .on_click(cx.listener(|this, _, _, cx| {
            this.plan_probe.gauge.details = true;
            cx.notify();
        }))
        .into_any_element()
}

impl Workspace {
    /// The open session's plan accounts (`session_accounts.rs`), when two or more on this computer pay for it. None
    /// for a session on another machine, on a saved provider or on an API key.
    pub(super) fn session_accounts(&self) -> Option<session_accounts::Accounts<'_>> {
        let session = self.code_session()?;
        if session.machine.is_some() || session.saved_provider || session.via != Via::Subscription {
            return None;
        }
        let folders = harness(session.agent).accounts()?;
        let picked = session.account.as_deref();
        // The live agent's account; the saved one when no agent runs. They differ while a pick waits.
        let running = session
            .connection
            .as_ref()
            .map_or(picked, |connection| connection.selected_account.as_deref());
        session_accounts::accounts(
            self.plan_probe.plans()?,
            session.agent,
            running,
            picked,
            folders.moves_running_session,
        )
    }

    /// The account the open session moves to at its next turn, while a pick waits: its name.
    pub(super) fn waiting_account(&self) -> Option<String> {
        if let Some(rows) = self.cloud_session_accounts() {
            let next = |row: &cloud_accounts::Row| row.chip == Some(session_accounts::Chip::NextTurn);
            return rows.into_iter().find(next).map(|row| row.choice.label);
        }
        self.session_accounts()?.waiting()
    }

    /// The open session runs on `account` (`""`: the agent's own login) from its next turn (`wb_thread_update`). The
    /// rows follow the session's summary when the workbench answers; a refusal shows as the composer's note.
    pub(super) fn pick_session_account(&mut self, account: String, cx: &mut Context<Self>) {
        let Some(id) = self.code_session().map(|session| session.id.clone()) else {
            return;
        };
        self.set_session_account(id, account, cx);
    }

    /// Session `id` runs on `account` from its next turn.
    pub(super) fn set_session_account(&mut self, id: String, account: String, cx: &mut Context<Self>) {
        if let Some(runs) = self.runs(&id) {
            runs.update_session(nexus_workbench::api::UpdateArgs {
                thread_id: id,
                account: Some(account),
                ..Default::default()
            });
        }
        cx.notify();
    }

    /// The open cloud session's accounts, when it runs on a plan and has two or more to pick from.
    pub(super) fn cloud_session_accounts(&self) -> Option<Vec<cloud_accounts::Row>> {
        let session = self.code_session()?;
        let machine = session.machine.as_deref()?;
        if !self.machine_source.is_cloud(machine)
            || session.saved_provider
            || session.via != Via::Subscription
            || nexus_workbench::cloud_agent::plan_sign_in_env(session.agent).is_none()
        {
            return None;
        }
        let account = self.cloud_ui.account.as_ref()?.as_ref().ok()?;
        let picked = session.account.as_deref();
        let running = session
            .connection
            .as_ref()
            .map_or(picked, |connection| connection.selected_account.as_deref());
        cloud_accounts::rows(cloud_accounts::choices_for(account, machine), running, picked)
    }

    /// The open cloud session runs on `account` from its next turn, once its machine has it. A refusal shows as the
    /// composer's note.
    pub(super) fn pick_cloud_account(&mut self, account: String, cx: &mut Context<Self>) {
        let Some(id) = self.code_session().map(|session| session.id.clone()) else {
            return;
        };
        let Some(machine) = self.cloud_machine_id(&id) else {
            return;
        };
        let sent = cloud_accounts::send(machine, account.clone());
        cx.spawn(async move |this, cx| {
            let sent = sent.await;
            let _ = this.update(cx, |this, cx| {
                match sent {
                    Ok(()) => this.set_session_account(id, account, cx),
                    Err(error) => {
                        let note = format!("The session keeps its account. {error}");
                        this.composer.edit(cx, |composer, _| composer.note = Some(note.into()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The person's own Nexus budget, never the organization's. "Provider plan allowances are separate." shows only
    /// when Nexus pays, with no plan in view to say so itself ([`Parts::separate_note`]).
    pub(super) fn budget_card(&self, parts: Parts, cx: &App) -> BudgetCard {
        let scope = self.org_scope.entity.read(cx);
        let card = scope
            .spend()
            .and_then(|spend| nexus_budget::card(spend, scope.own_budget()));
        let Some(card) = card else {
            return BudgetCard {
                figure: None,
                rest: "Reading your budget…".into(),
                used: None,
                lines: Vec::new(),
            };
        };
        let words = nexus_budget::words(&card, chrono::Utc::now());
        let mut lines: Vec<SharedString> = vec![words.caption.into()];
        if parts.separate_note() {
            lines.push("Provider plan allowances are separate.".into());
        }
        BudgetCard {
            figure: Some(words.figure.into()),
            rest: words.rest.into(),
            used: words.used_share,
            lines,
        }
    }

    /// The person's Nexus budget under a plan's body ([`Parts::PlanThenNexus`]): only while a plan pays and they are
    /// signed in to Nexus, and once its figures are read, so the plan shows on its own until they come.
    fn nexus_under_plan(&self, payer: GaugePayer, cx: &App) -> Option<BudgetCard> {
        let GaugePayer::Plan { .. } = payer else {
            return None;
        };
        let signed_in = self.account_gateway().is_some();
        let parts = parts(Source::Plan(self.code_form.agent), signed_in);
        let read = self.org_scope.entity.read(cx).spend().is_some();
        (parts == Parts::PlanThenNexus && read).then(|| self.budget_card(parts, cx))
    }

    /// The open session's cost and how full its context is.
    pub(super) fn session_facts(&self, source: Option<Source>) -> Vec<(SharedString, SharedString)> {
        let Some(session) = self.code_session() else {
            return Vec::new();
        };
        let mut facts = Vec::new();
        // On the person's plan the bars above are the usage: the agent's dollar estimate is left out.
        if !session.plan_billed() {
            let cost = if source == Some(Source::Nexus) {
                usd_rounded_cents(session.cost_usd)
            } else {
                format!("{} est.", usd_rounded_cents(session.cost_usd))
            };
            facts.push(("This session".into(), cost.into()));
        }
        if let (Some((tokens, size)), Some((_, percent))) = (session.context, share(session.context)) {
            facts.push((
                "Context".into(),
                format!("{} of {} ({percent}%)", compact_caps(tokens), compact_caps(size)).into(),
            ));
        }
        facts
    }

    /// Who pays for the new session, as the gauge tells payers apart.
    fn home_payer(&self, cx: &App) -> GaugePayer {
        let form = &self.code_form;
        match gauge_look::only_payer(form.agent) {
            Some(gauge_look::OnlyPayer::Profile) => return GaugePayer::Profile,
            Some(gauge_look::OnlyPayer::Budget) => return GaugePayer::Budget,
            _ => {}
        }
        // The plan pays and lists its logins. One login on Cloud that still needs its set up lists as a row too, so its
        // Set up is one click away.
        let logins = self.chip_accounts().len();
        if logins > 0 {
            return GaugePayer::Plan { logins: logins.max(2) };
        }
        let payer = form.row_pay(form.agent, &self.org_label(cx)).payer;
        gauge_look::gauge_payer(payer, form.selected_provider(), self.is_local(), 1)
    }

    /// Who pays for the open session; None when its plan or budget can't be read, as before.
    fn session_payer(&self) -> Option<GaugePayer> {
        let (source, _, _) = self.composer_plan()?;
        Some(match source {
            Source::Nexus => GaugePayer::Budget,
            Source::Plan(_) => GaugePayer::Plan {
                logins: self
                    .session_accounts()
                    .map(|accounts| accounts.rows.len())
                    .or_else(|| self.cloud_session_accounts().map(|rows| rows.len()))
                    .unwrap_or(1),
            },
        })
    }

    /// The gauge in the composer's strip: the payer's mark (rule M1), its number while the strip has room (rule Q5),
    /// and no chevron. Hover names who pays and what is left; a click opens the popover in place.
    pub(super) fn render_gauge(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.code_session().is_some();
        let payer = if session {
            self.session_payer()?
        } else {
            self.home_payer(cx)
        };
        let tier = self.composer.state(cx).layout.strip;
        let parts = self.usage_parts();
        let (used, low, text, hint) = match payer {
            GaugePayer::Plan { .. } => match parts {
                Some(parts) => (parts.used, parts.low, parts.text, parts.hint),
                None => (None, false, None, "Who pays, and what your plan has left".into()),
            },
            GaugePayer::Budget => {
                let card = self.budget_card(Parts::Nexus, cx);
                let text = card.used.map(|used| format!("{:.0}%", used * 100.));
                let hint = parts.map_or_else(
                    || "Your budget. Provider plan allowances are separate.".into(),
                    |parts| parts.hint,
                );
                (None, false, text, hint)
            }
            GaugePayer::Key | GaugePayer::Server => {
                let name = self.code_form.selected_provider().map(|provider| provider.name.clone());
                let hint = match name {
                    Some(name) => format!("{name} pays. It doesn't report usage to Nexus."),
                    None => "Pick a provider to run on".into(),
                };
                (None, false, None, hint)
            }
            GaugePayer::Profile => (None, false, None, "The profile's own sign-in pays".into()),
            GaugePayer::Checking => (None, false, None, "Checking who pays…".into()),
        };
        // A pick waits for the session's next turn (`session_accounts.rs`): the gauge still reads the account this turn
        // runs on, and says where the next one starts.
        let waiting = if session { self.waiting_account() } else { None };
        let hint = SharedString::from(match &waiting {
            Some(name) => format!("Moves to {name} at the next turn. {hint}"),
            None => hint,
        });
        let open = self.overlay.gauge();
        let chip = h_flex()
            .id("gauge")
            .debug_selector(|| "gauge".into())
            .role(Role::Button)
            .aria_label(hint.clone())
            .flex_none()
            .h(px(26.))
            .px(px(4.))
            .gap(px(5.))
            .rounded(px(6.))
            .text_size(px(13.))
            .text_color(palette.faint)
            .cursor_pointer()
            .hover(|style| style.text_color(palette.foreground))
            .when(open, |chip| chip.bg(palette.menu_hover).text_color(palette.foreground))
            // The popover says what the tooltip does, so the tooltip rests while it is open.
            .when(!open, |chip| chip.tip_status(hint.clone()))
            .menu_trigger(
                open,
                cx,
                |this| this.overlay.gauge(),
                |this, _, cx| this.toggle_gauge(cx),
            )
            .children(waiting.map(|_| {
                motion::fade_in(
                    Icon::new(Lucide::Shuffle).size(px(12.)).text_color(palette.muted),
                    "gauge-waiting",
                )
            }))
            .child(gauge_mark(mark_for(payer), used, low, palette))
            .when(tier.gauge_number, |chip| chip.children(text));
        Some(
            div()
                .relative()
                .flex_none()
                .child(chip)
                .children(self.render_gauge_popover(payer, palette, cx))
                .into_any_element(),
        )
    }

    /// The popover, while open or leaving; anchored to the gauge's frame, which must be `relative`.
    fn render_gauge_popover(&self, payer: GaugePayer, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let phase = motion::presence("gauge", self.overlay.gauge(), cx)?;
        let look = self.gauge_look(payer, palette, cx)?;
        let card = menu_box("gauge-popover", WIDTH, palette)
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if this.overlay.gauge() {
                    this.close_gauge(cx);
                }
            }))
            .child(gauge_popover(look, palette));
        // Under Home's large composer it drops from the gauge; over a session's it rises from it (as `stash.rs`).
        let (anchor, offset, travel) = if matches!(self.view, View::NewCode) {
            (Anchor::TopRight, point(px(0.), px(34.)), -RISE)
        } else {
            (Anchor::BottomRight, point(px(0.), px(-8.)), RISE)
        };
        let card = phase.menu("gauge", travel, card);
        Some(
            div()
                .absolute()
                .top_0()
                .right_0()
                .child(
                    deferred(
                        anchored()
                            .anchor(anchor)
                            .offset(offset)
                            .snap_to_window_with_margin(px(12.))
                            .child(card),
                    )
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }

    /// What the popover shows for `payer`.
    fn gauge_look(&self, payer: GaugePayer, palette: Palette, cx: &mut Context<Self>) -> Option<GaugeLook> {
        let now = crate::code::now_ms();
        if self.code_session().is_some() {
            return self.session_look(payer, now, palette, cx);
        }
        let who_pays = self.gauge_who_pays(palette, cx);
        let kind = body_for(payer);
        let body = match kind {
            BodyKind::Rows if self.plan_probe.gauge.details => self.limits_body(now, cx),
            BodyKind::Rows => {
                let mut after = vec![account_chip::switching_row(
                    "launch-account-switching",
                    self.code_form.agent,
                    "Near a limit, a session moves to the account with the most left".into(),
                    palette,
                    cx,
                )];
                // The rows show two limits each; Usage details shows every limit of the login sessions start on.
                if self.composer_plan().is_some() {
                    after.push(usage_details_row(palette, cx));
                }
                GaugeBody::Rows {
                    heading: "New sessions start on".into(),
                    rows: self.new_session_rows(cx),
                    after,
                }
            }
            BodyKind::Limits => self.limits_body(now, cx),
            BodyKind::Budget => GaugeBody::Budget(self.budget_card(Parts::Nexus, cx)),
            BodyKind::Key => match self.code_form.selected_provider() {
                Some(provider) => GaugeBody::Key {
                    provider: provider.name.clone().into(),
                    lines: vec![format!("{} doesn't report usage to Nexus.", provider.name).into()],
                },
                None => GaugeBody::None,
            },
            BodyKind::None => GaugeBody::None,
        };
        let links = match kind {
            BodyKind::Rows => vec![self.accounts_link(cx), self.gauge_page_link(PageId::Subscriptions, cx)],
            BodyKind::Limits => vec![self.gauge_page_link(PageId::Subscriptions, cx)],
            BodyKind::Budget => vec![self.gauge_page_link(PageId::Usage, cx)],
            BodyKind::Key => vec![GaugeLink {
                id: "gauge-providers".into(),
                label: "Manage providers…".into(),
                click: click(cx.listener(|this, _, window, cx| {
                    this.close_gauge(cx);
                    this.open_settings(SettingsSection::LocalProviders, window, cx);
                })),
            }],
            BodyKind::None => Vec::new(),
        };
        Some(GaugeLook {
            who_pays,
            body,
            nexus: self.nexus_under_plan(payer, cx),
            facts: Vec::new(),
            links,
        })
    }

    /// The open session (design board S2): Who pays is a fact, set when it started; then the accounts it runs on, or
    /// its plan's limits, or the budget; then its cost and context.
    fn session_look(&self, payer: GaugePayer, now: i64, palette: Palette, cx: &mut Context<Self>) -> Option<GaugeLook> {
        let (source, _, _) = self.composer_plan()?;
        let name = match source {
            Source::Plan(agent) => plan_payer_label(agent),
            Source::Nexus => self.via_name(Via::Nexus, cx),
        };
        let who_pays = WhoPays::Fact {
            name: name.into(),
            note: Some("Set when it started".into()),
            reasons: Vec::new(),
        };
        let heading: SharedString = "This session runs on".into();
        let mut accounts = false;
        let body = match body_for(payer) {
            BodyKind::Rows => {
                accounts = true;
                if let Some(found) = self.session_accounts() {
                    let (rows, after) = session_accounts::plan_rows(&found, now, palette, cx);
                    GaugeBody::Rows {
                        heading,
                        rows,
                        after: vec![after],
                    }
                } else if let Some(rows) = self.cloud_session_accounts() {
                    GaugeBody::Rows {
                        heading,
                        rows: cloud_accounts::plan_rows(&rows, cx),
                        after: vec![quiet(cloud_accounts::CLOUD_ROWS_NOTE, palette)],
                    }
                } else {
                    self.limits_body(now, cx)
                }
            }
            BodyKind::Budget => GaugeBody::Budget(self.budget_card(Parts::Nexus, cx)),
            _ => self.limits_body(now, cx),
        };
        let page = if source == Source::Nexus {
            PageId::Usage
        } else {
            PageId::Subscriptions
        };
        let mut links = Vec::new();
        if accounts {
            links.push(self.accounts_link(cx));
        }
        links.push(self.gauge_page_link(page, cx));
        Some(GaugeLook {
            who_pays,
            body,
            nexus: self.nexus_under_plan(payer, cx),
            facts: self.session_facts(Some(source)),
            links,
        })
    }

    /// One plan's limits, with its banked resets; or why they can't be read.
    fn limits_body(&self, now: i64, cx: &mut Context<Self>) -> GaugeBody {
        let Some((source, read, _)) = self.composer_plan() else {
            return GaugeBody::None;
        };
        let mut body = plan_body(source, read, now);
        if let (GaugeBody::Limits(one), PlanRead::Read(Some(plan))) = (&mut body, read) {
            one.extra = self.banked_extra(plan, cx);
        }
        body
    }

    /// "Add or manage accounts…": Settings › Agents.
    fn accounts_link(&self, cx: &mut Context<Self>) -> GaugeLink {
        GaugeLink {
            id: "gauge-accounts".into(),
            label: "Add or manage accounts…".into(),
            click: click(cx.listener(|this, _, window, cx| {
                this.close_gauge(cx);
                this.open_settings(SettingsSection::Page(PageId::Agents), window, cx);
            })),
        }
    }

    /// The Settings page of the payer: plans, or usage.
    fn gauge_page_link(&self, page: PageId, cx: &mut Context<Self>) -> GaugeLink {
        let label = if page == PageId::Usage {
            "Usage in Settings"
        } else {
            "Plans in Settings"
        };
        GaugeLink {
            id: "gauge-settings".into(),
            label: label.into(),
            click: click(cx.listener(move |this, _, window, cx| {
                this.close_gauge(cx);
                this.open_native(page, window, cx);
            })),
        }
    }

    /// Opens or closes the popover. Open, it reads the plans again when the read is old, and the session's cloud
    /// accounts; it shows the new figures when they come.
    pub(super) fn toggle_gauge(&mut self, cx: &mut Context<Self>) {
        self.toggle_overlay(Overlay::Gauge);
        self.plan_probe.gauge.select_open = false;
        self.plan_probe.gauge.details = false;
        self.plan_probe.gauge.confirm_reset = None;
        if self.overlay.gauge() {
            self.probe_plans(cx);
            if let Some(id) = self.code_session().map(|session| session.id.clone()) {
                self.read_cloud_accounts(&id, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn close_gauge(&mut self, cx: &mut Context<Self>) {
        self.overlay.close_gauge();
        self.plan_probe.gauge.select_open = false;
        self.plan_probe.gauge.details = false;
        self.plan_probe.gauge.confirm_reset = None;
        cx.notify();
    }

    /// The resets a plan banks (Codex), with Use a reset (rule M11). The first press asks again; the second spends.
    pub(super) fn banked_extra(&self, plan: &PlanUsage, cx: &mut Context<Self>) -> Option<RowExtra> {
        let resets = plan.resets.as_ref().filter(|resets| resets.available > 0)?;
        if !crate::agents::ui(plan.agent).banks_resets() {
            return None;
        }
        let text = match resets.available {
            1 => "1 free limit reset banked".to_string(),
            n => format!("{n} free limit resets banked"),
        };
        let key = reset_key(plan);
        let asking = self.plan_probe.gauge.confirm_reset.as_ref() == Some(&key);
        let label = match () {
            _ if self.plan_probe.gauge.resetting => "Using a reset…",
            _ if asking => "Use a reset now?",
            _ => "Use a reset",
        };
        let spend = plan.clone();
        Some(RowExtra {
            text: text.into(),
            action: Some(RowAction {
                id: format!("gauge-reset-{key}").into(),
                label: label.into(),
                click: (!self.plan_probe.gauge.resetting)
                    .then(|| click(cx.listener(move |this, _, _, cx| this.use_banked_reset(&spend, cx)))),
                cancel: asking.then(|| {
                    click(cx.listener(|this, _, _, cx| {
                        this.plan_probe.gauge.confirm_reset = None;
                        cx.notify();
                    }))
                }),
            }),
        })
    }

    /// Spends one of `plan`'s banked resets on the second press, as Settings does (`subscriptions::spend_reset`).
    fn use_banked_reset(&mut self, plan: &PlanUsage, cx: &mut Context<Self>) {
        let key = reset_key(plan);
        if self.plan_probe.gauge.resetting {
            return;
        }
        if self.plan_probe.gauge.confirm_reset.as_ref() != Some(&key) {
            self.plan_probe.gauge.confirm_reset = Some(key);
            cx.notify();
            return;
        }
        self.plan_probe.gauge.confirm_reset = None;
        let attempt = self
            .plan_probe
            .gauge
            .attempts
            .entry(key.clone())
            .or_insert_with(|| uuid::Uuid::new_v4().to_string())
            .clone();
        let projects = self.runner.as_ref().map(|runner| runner.projects());
        let spending = match crate::pages::subscriptions::spend_reset(plan, attempt, projects) {
            Ok(spending) => spending,
            Err(error) => {
                self.composer.pass_note(error, cx);
                return;
            }
        };
        self.plan_probe.gauge.resetting = true;
        cx.spawn(async move |this, cx| {
            let used = spending.await;
            let _ = this.update(cx, |this, cx| {
                this.plan_probe.gauge.resetting = false;
                match used {
                    Ok(note) => {
                        this.plan_probe.gauge.attempts.remove(&key);
                        this.composer.pass_note(note, cx);
                    }
                    // The attempt stays, so pressing again retries it.
                    Err(error) => this.composer.pass_note(error, cx),
                }
                this.plan_probe.forget();
                this.probe_plans(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
#[path = "gauge_tests.rs"]
mod tests;
