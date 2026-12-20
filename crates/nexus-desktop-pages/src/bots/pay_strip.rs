//! The gauge in a bot's strip, as the session's (design page "Bots pick a plan the desktop way", boards B3, B5 and
//! B6). Its popover is the shared one (`nexus_desktop_ui::gauge_popover`): Who pays as the bots' two-option switch,
//! then the plan's logins as New session lists them, one login's limits, or the budget; then the links. The rules are
//! in `who_pays.rs`. The popover opens over `MENU_IN` and leaves over `MENU_OUT` (`motion::presence`); with less
//! motion it shows at once.

use nexus_task::SpawnBoxed;
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::{Bot, BotPays};
use nexus_cloud::desktop::BotAccounts;
use nexus_desktop_ui::gauge_popover::{
    BudgetCard, Click, GaugeBody, GaugeLink, GaugeLook, PayChoice, PaySegment, Payer as GaugePayer, PlanRow, RowEnd,
    WhoPays, body_for, click, gauge_mark, gauge_popover, mark_for,
};
use nexus_desktop_ui::menu::{MenuTrigger as _, glass_menu_box, menu_layer};
use nexus_desktop_ui::usage_donut::usage_gauge;
use nexus_workbench::plans::PlanUsage;

use super::BotPage;
use super::who_pays::{self, BotLogin, Gauge, Lock, OnCloud, PayFacts, Payer, Strip};
use crate::PageId;
use crate::palette::Palette;
use crate::plan_rows;
use crate::subscriptions;

/// Opens a Settings page from the strip's pop-ups.
pub type OpenPage = Rc<dyn Fn(PageId, &mut Window, &mut App)>;

/// Set up: asks for a login's cloud approval in the browser.
pub type SetUp = Rc<dyn Fn(PlanUsage, &mut Window, &mut App)>;

/// What the page reads from the window that shows it. The page reads the facts each time it draws, so a budget or
/// plan setting that changes under an open page shows at once.
#[derive(Clone)]
pub struct PayLinks {
    pub facts: Rc<dyn Fn(&App) -> PayFacts>,
    pub open_page: OpenPage,
    /// One login's limits, as the session's usage popover shows them. None: no Claude login on this computer.
    pub limits: Rc<dyn Fn(Option<&PlanUsage>) -> GaugeBody>,
    /// Reads the plans and the cloud setup again when they are old: the gauge opened.
    pub refresh: Rc<dyn Fn(&mut Window, &mut App)>,
    /// Set up: asks for a login's cloud approval in the browser, as New session's row does.
    pub set_up: SetUp,
    /// Opens a run's session from History's details.
    pub open_session: super::history::OpenSession,
}

/// The line under the checked login of a bot with no pin.
const FOLLOWS: &str = "Follows New sessions";

/// Wide enough for a long work email beside its plan, and two meters under it: the session gauge's width.
const GAUGE_WIDTH: f32 = 320.;

impl BotPage {
    /// Where the strip reads plans and the person's budget, and how its links open Settings. Reads the bot's account
    /// too: the gauge reads the login the bot runs on.
    pub fn set_pay_links(&mut self, links: PayLinks, cx: &mut Context<Self>) {
        self.pay.links = Some(links);
        self.read_accounts(cx);
    }

    /// The strip for `bot` now.
    pub(super) fn pay_strip(&self, bot: &Bot, cx: &App) -> Option<Strip> {
        who_pays::strip(bot, &self.pay_facts(cx), self.picked())
    }

    /// The login pinned for the bot, once read: `""` is the agent's own. None: it follows the login new sessions start
    /// on.
    fn picked(&self) -> Option<&str> {
        self.pay.accounts.as_ref()?.pinned.as_deref()
    }

    /// What the window knows now about plans and the person's budget. Nothing known without links.
    pub(super) fn pay_facts(&self, cx: &App) -> PayFacts {
        self.pay
            .links
            .as_ref()
            .map(|links| (links.facts)(cx))
            .unwrap_or_default()
    }

    fn toggle_gauge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pay.open = !self.pay.open;
        if self.pay.open {
            self.read_accounts(cx);
            if let Some(refresh) = self.pay.links.as_ref().map(|links| links.refresh.clone()) {
                refresh(window, cx);
            }
        }
        cx.notify();
    }

    /// Read the cloud account the bot runs on, off the window's thread (the keychain can be slow).
    fn read_accounts(&mut self, cx: &mut Context<Self>) {
        let Some(cloud) = nexus_desktop_sessions::cloud::get() else {
            return;
        };
        let bot = self.id.clone();
        let read = nexus_desktop_sessions::code_run::runtime().spawn_blocking_boxed(move || cloud.bot_accounts(&bot));
        cx.spawn(async move |this, cx| {
            let Ok(accounts) = read.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.pay.accounts = Some(accounts);
                cx.notify();
            });
        })
        .detach();
    }

    /// Who pays from now on. The popover stays open: what the new payer has left shows under the choice.
    pub(super) fn pick_payer(&mut self, payer: Payer, cx: &mut Context<Self>) {
        let pays = match payer {
            Payer::Plan => BotPays::Plan,
            Payer::Budget => BotPays::Credits,
        };
        let id = self.id.clone();
        self.bots.update(cx, |bots, cx| bots.set_pays(&id, pays, cx));
    }

    /// The bot runs on login `login` from its next run, pinned: it no longer follows new sessions. The check moves at
    /// once; a failed save reads the pin again, so the gauge never shows a pick that did not stick.
    fn pick_account(&mut self, login: String, cx: &mut Context<Self>) {
        let Some(cloud) = nexus_desktop_sessions::cloud::get() else {
            return;
        };
        self.pay.accounts.get_or_insert_default().pinned = Some(login.clone());
        let bot = self.id.clone();
        let saved = nexus_desktop_sessions::code_run::runtime()
            .spawn_blocking_boxed(move || cloud.set_bot_login(&bot, Some(&login)));
        cx.spawn(async move |this, cx| {
            let failed = match saved.await {
                Ok(Ok(())) => return,
                Ok(Err(error)) => error,
                Err(error) => error.to_string(),
            };
            let _ = this.update(cx, |this, cx| {
                eprintln!("nexus-desktop: bot account pick: {failed}");
                this.read_accounts(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// A run's "Switch account": the gauge's account list.
    pub(super) fn open_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pay.open {
            self.toggle_gauge(window, cx);
        }
    }

    /// A run's "Use Claude plan": the budget refused it.
    pub(super) fn use_plan(&mut self, cx: &mut Context<Self>) {
        self.pick_payer(Payer::Plan, cx);
    }

    /// What a run note offers for the login the bot's run takes (boards N2 and N3).
    pub(super) fn plan_fix(&self, cx: &App) -> who_pays::PlanFix {
        who_pays::plan_fix(&self.pay_facts(cx), self.picked())
    }

    /// A run note's Set up: the login's cloud approval, in the browser. The note waits while it does.
    pub(super) fn set_up_login(&mut self, login: PlanUsage, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(set_up) = self.pay.links.as_ref().map(|links| links.set_up.clone()) {
            set_up(login, window, cx);
        }
        cx.notify();
    }

    pub(super) fn open_page(&mut self, page: PageId, window: &mut Window, cx: &mut Context<Self>) {
        self.pay.open = false;
        if let Some(open) = self.pay.links.as_ref().map(|links| links.open_page.clone()) {
            open(page, window, cx);
        }
        cx.notify();
    }

    /// The session's gauge: the payer's mark and what is left, and the shared popover. None where the bot runs on the
    /// person's own runner, whose sign-in pays. In the strip it is the session's chip, and its popover rises over it.
    /// On the Overview (design page "Bot Overview: who pays moves into the gauge", board O1) the chip also names what
    /// pays, the bot's login or the budget, with a chevron, and its popover drops under it: the row sits high on the
    /// page.
    pub(super) fn render_gauge(
        &mut self,
        bot: &Bot,
        at: GaugeAt,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let facts = self.pay_facts(cx);
        let strip = who_pays::strip(bot, &facts, self.picked())?;
        let (used, low) = match strip.gauge.unwrap_or(Gauge::Empty) {
            Gauge::Empty => (None, false),
            Gauge::Used { percent, low } => (Some(percent), low),
        };
        let payer = gauge_payer(&strip, &facts);
        let open = self.pay.open;
        let hint: SharedString = match strip.payer {
            Payer::Plan => format!("Runs on your {}", who_pays::plan_name(bot)),
            Payer::Budget => format!("Runs on the {}", who_pays::budget_name(&facts.org)),
        }
        .into();
        // On the Overview, what pays by name: the login the bot runs on (none while unread), or the budget in full.
        let name = match (at, strip.payer) {
            (GaugeAt::Strip, _) => None,
            (GaugeAt::Overview, Payer::Plan) => self.bot_login_name(cx),
            (GaugeAt::Overview, Payer::Budget) => Some(who_pays::budget_name(&facts.org)),
        };
        let (id, chip) = match at {
            GaugeAt::Strip => ("bot-pay-gauge", usage_gauge("bot-pay-gauge", hint, open, palette)),
            GaugeAt::Overview => ("bot-overview-account", overview_chip(hint, open, palette)),
        };
        let gauge = chip
            .debug_selector(move || id.into())
            .menu_trigger(
                open,
                cx,
                |this: &Self| this.pay.open,
                |this, window, cx| this.toggle_gauge(window, cx),
            )
            .child(gauge_mark(mark_for(payer), used, low, palette))
            .children(used.map(|used| format!("{used}%")))
            .children(name.map(|name| div().min_w_0().truncate().text_color(palette.foreground).child(name)))
            .when(at == GaugeAt::Overview, |chip| {
                chip.child(
                    Icon::new(if open { Lucide::ChevronUp } else { Lucide::ChevronDown })
                        .size(px(12.))
                        .flex_none()
                        .text_color(palette.icon),
                )
            });
        let card = crate::motion::presence("bot-pay-gauge-card", open, cx).map(|phase| {
            let look = self.gauge_look(bot, &strip, payer, &facts, palette, cx);
            let body = glass_menu_box("bot-pay-gauge-box", GAUGE_WIDTH, palette)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_gauge(cx)))
                .child(gauge_popover(look, palette));
            match at {
                GaugeAt::Strip => pop_layer(phase.menu("bot-pay-gauge-pop", 4., body)).into_any_element(),
                GaugeAt::Overview => drop_layer(phase.menu("bot-pay-gauge-pop", -4., body)).into_any_element(),
            }
        });
        Some(div().relative().child(gauge).children(card).into_any_element())
    }

    fn close_gauge(&mut self, cx: &mut Context<Self>) {
        if self.pay.open {
            self.pay.open = false;
            cx.notify();
        }
    }

    /// What the popover shows: Who pays, then the payer's body, then the links (rule M8).
    fn gauge_look(
        &self,
        bot: &Bot,
        strip: &Strip,
        payer: GaugePayer,
        facts: &PayFacts,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> GaugeLook {
        let saving = matches!(
            self.bots.read(cx).saving(&self.id),
            nexus_desktop_models::bots::WriteState::Sending
        );
        let who_pays = who_pays_part(bot, strip, &facts.org, saving, palette, cx);
        let links = self.pay.links.clone();
        let (body, links) = match (strip.locked, body_for(payer)) {
            // A company bot runs on the organization's budget, not the person's: no card of theirs.
            (Some(Lock::Company), _) => (GaugeBody::None, vec![page_link("bot-pay-usage", PageId::Usage, cx)]),
            (_, nexus_desktop_ui::gauge_popover::BodyKind::Budget) => (
                GaugeBody::Budget(budget_card(facts)),
                vec![page_link("bot-pay-usage", PageId::Usage, cx)],
            ),
            (_, nexus_desktop_ui::gauge_popover::BodyKind::Rows) => {
                let rows = self.login_rows(facts, cx);
                let body = GaugeBody::Rows {
                    heading: "This bot runs on".into(),
                    rows,
                    after: vec![switching_row(palette, cx)],
                };
                (body, plan_links(cx))
            }
            _ => {
                let login = who_pays::bot_login(facts, self.picked()).map(|login| &login.plan);
                let only = facts
                    .logins
                    .as_deref()
                    .and_then(|logins| logins.first())
                    .map(|login| &login.plan);
                let body = links.map_or(GaugeBody::None, |links| (links.limits)(login.or(only)));
                (body, plan_links(cx))
            }
        };
        GaugeLook {
            who_pays,
            body,
            // Who pays picks the bot's payer: its budget shows only as its own body, never under a plan's.
            nexus: None,
            facts: Vec::new(),
            links,
        }
    }

    /// The logins New session lists, the bot's checked. One with no cloud approval yet is greyed out with Set up, or a
    /// turning mark while its approval waits. A pick saves the bot's account.
    fn login_rows(&self, facts: &PayFacts, cx: &mut Context<Self>) -> Vec<PlanRow> {
        let set_up = self.pay.links.as_ref().map(|links| links.set_up.clone());
        let pick = |id: String| click(cx.listener(move |this: &mut Self, _, _, cx| this.pick_account(id.clone(), cx)));
        login_rows(facts, self.picked(), "bot-account", set_up, &pick)
    }
}

/// "Switch accounts automatically", the one setting sessions use too: near a limit, a run starts on the login with the
/// most left. It saves at once, as the session's row does.
pub(crate) fn switching_row<V: 'static>(palette: Palette, cx: &mut Context<V>) -> AnyElement {
    use nexus_workbench::event::SessionAgent;
    let on = subscriptions::switching(SessionAgent::Claude);
    let flip = click(cx.listener(move |_: &mut V, _, _, cx| {
        subscriptions::note_switching(SessionAgent::Claude, !on);
        let saving = subscriptions::set_switching(SessionAgent::Claude, !on, cx.background_executor());
        cx.spawn(async move |_, _| {
            if let Err(error) = saving.await {
                subscriptions::note_switching(SessionAgent::Claude, on);
                eprintln!("nexus-desktop: bot switching: {error}");
            }
        })
        .detach();
        cx.notify();
    }));
    let caption = "Near a limit, a run starts on the account with the most left".to_string();
    plan_rows::switching_row("bot-account-switching", on, caption, flip, palette)
}

impl BotPage {
    /// The login the bot runs on, by name, for the Overview's Account row. None while unread.
    pub(super) fn bot_login_name(&self, cx: &App) -> Option<String> {
        let facts = self.pay_facts(cx);
        who_pays::bot_login(&facts, self.picked()).map(|login| subscriptions::login_name(&login.plan))
    }
}

/// What the gauge keeps: its links to the window, whether its popover is open and the bot's account last read.
#[derive(Default)]
pub(super) struct PayState {
    pub links: Option<PayLinks>,
    pub open: bool,
    pub accounts: Option<BotAccounts>,
}

/// Who pays, as the gauge tells payers apart: a plan with as many rows as it lists, or the budget.
fn gauge_payer(strip: &Strip, facts: &PayFacts) -> GaugePayer {
    match strip.payer {
        Payer::Budget => GaugePayer::Budget,
        Payer::Plan => {
            let logins = facts.logins.as_deref().unwrap_or_default();
            // One login that still needs its setup lists as a row too, so its Set up is one click away.
            let set_up = logins.iter().any(|login| !matches!(login.cloud, OnCloud::Ready(_)));
            GaugePayer::Plan {
                logins: if set_up { logins.len().max(2) } else { logins.len() },
            }
        }
    }
}

/// Who pays at the top of the popover: the bots' two-option switch, with a locked choice greyed out and its reason in a
/// line; a company bot's budget as a fact. A pick saves for every run from now on.
fn who_pays_part(
    bot: &Bot,
    strip: &Strip,
    org: &str,
    saving: bool,
    palette: Palette,
    cx: &mut Context<BotPage>,
) -> WhoPays {
    if let Some(Lock::Company) = strip.locked {
        return WhoPays::Fact {
            name: who_pays::budget_name(org).into(),
            note: None,
            reasons: pay_reasons(bot, strip, org, palette),
        };
    }
    let pick = |payer: Payer| {
        (!saving).then(|| click(cx.listener(move |this: &mut BotPage, _, _, cx| this.pick_payer(payer, cx))))
    };
    WhoPays::Switch {
        options: pay_segments(bot, strip, org, "bot-pays", &pick),
        reasons: pay_reasons(bot, strip, org, palette),
    }
}

/// The switch's two segments, `{prefix}-plan` and `{prefix}-budget`: the plan greyed out while it is locked. `pick`
/// is a segment's click; None while a pick can't land yet.
pub(crate) fn pay_segments(
    bot: &Bot,
    strip: &Strip,
    org: &str,
    prefix: &str,
    pick: &dyn Fn(Payer) -> Option<Click>,
) -> Vec<PaySegment> {
    let option = |part: &str, icon: Lucide, name: String, payer: Payer, locked: bool| PaySegment {
        choice: PayChoice {
            id: format!("{prefix}-{part}").into(),
            name: name.into(),
            on: strip.payer == payer,
            locked,
            click: pick(payer),
        },
        icon,
    };
    vec![
        option(
            "plan",
            Lucide::Sparkles,
            who_pays::plan_name(bot),
            Payer::Plan,
            strip.locked.is_some(),
        ),
        option(
            "budget",
            Lucide::Wallet,
            who_pays::budget_name(org),
            Payer::Budget,
            false,
        ),
    ]
}

/// The lines under Who pays: why the plan is locked, then, where the person can pick, that a pick holds for every run.
pub(crate) fn pay_reasons(bot: &Bot, strip: &Strip, org: &str, palette: Palette) -> Vec<AnyElement> {
    let line = |text: String| note(text, palette).into_any_element();
    let every_run = (strip.locked != Some(Lock::Company)).then(|| line(who_pays::EVERY_RUN.into()));
    strip
        .locked
        .map(|lock| line(who_pays::lock_reason(lock, bot, org)))
        .into_iter()
        .chain(every_run)
        .collect()
}

/// This computer's logins as rows, `{prefix}-{ix}`, the one whose cloud account is `picked` checked. One with no cloud
/// approval yet is greyed out with Set up, or a turning mark while its approval waits; a used-up one says so in amber
/// (board N1). `pick` is a ready row's click, with its cloud account.
pub(crate) fn login_rows(
    facts: &PayFacts,
    picked: Option<&str>,
    prefix: &str,
    set_up: Option<SetUp>,
    pick: &dyn Fn(String) -> Click,
) -> Vec<PlanRow> {
    // A bot with no pin follows New sessions: its checked row says so (issue #1816).
    let follows = picked.is_none();
    let picked = who_pays::bot_login(facts, picked).map(|login| login.plan.account.clone());
    let now = nexus_workbench::now_ms();
    facts
        .logins
        .iter()
        .flatten()
        .enumerate()
        .map(|(ix, login)| {
            let BotLogin { plan, cloud, .. } = login;
            let checked = picked.as_ref() == Some(&plan.account);
            let end = match (cloud, &set_up) {
                (OnCloud::NotSetUp | OnCloud::Failed(_), Some(set_up)) => {
                    let (set_up, plan) = (set_up.clone(), plan.clone());
                    RowEnd::SetUp(click(move |_, window, cx| set_up(plan.clone(), window, cx)))
                }
                (OnCloud::SettingUp, _) => RowEnd::SettingUp,
                _ => RowEnd::Check(checked),
            };
            let used_up = plan_rows::used_up_line(plan, now);
            let warn = matches!(cloud, OnCloud::Ready(_)) && used_up.is_some();
            let state = match cloud {
                OnCloud::Ready(_) => used_up.map(Into::into),
                OnCloud::NotSetUp => Some("Not set up on Cloud".into()),
                OnCloud::SettingUp => Some("Approve in your browser…".into()),
                OnCloud::Failed(why) => Some(format!("Not set up on Cloud. {why}").into()),
            };
            // A ready row's pick pins its login.
            let ready = matches!(cloud, OnCloud::Ready(_)).then(|| who_pays::login_key(plan).to_string());
            PlanRow {
                id: format!("{prefix}-{ix}").into(),
                name: subscriptions::login_name(plan).into(),
                plan: Some(subscriptions::plan_name(plan).into()),
                hint: (checked && follows).then(|| FOLLOWS.into()),
                end,
                state,
                warn,
                off: ready.is_none(),
                dim: false,
                meters: plan_rows::meters(plan),
                resets: checked
                    .then(|| plan_rows::resets_line(plan, now))
                    .flatten()
                    .map(Into::into),
                extra: None,
                // The followed login can be pinned too.
                click: ready.filter(|_| !checked || follows).map(pick),
            }
        })
        .collect()
}

/// The person's own budget, as the sidebar's card says it.
pub(crate) fn budget_card(facts: &PayFacts) -> BudgetCard {
    match &facts.budget {
        None => BudgetCard {
            figure: None,
            rest: "Reading your budget…".into(),
            used: None,
            lines: Vec::new(),
        },
        Some(budget) => BudgetCard {
            figure: Some(budget.figure.clone().into()),
            rest: budget.rest.clone().into(),
            used: budget.used_share,
            lines: vec![
                budget.caption.clone().into(),
                "Provider plan allowances are separate.".into(),
            ],
        },
    }
}

/// "Add or manage accounts…" (Settings › Agents, where New session's logins are) and "Plans in Settings".
fn plan_links(cx: &mut Context<BotPage>) -> Vec<GaugeLink> {
    vec![
        GaugeLink {
            id: "bot-pay-accounts".into(),
            label: "Add or manage accounts…".into(),
            click: click(cx.listener(|this: &mut BotPage, _, window, cx| this.open_page(PageId::Agents, window, cx))),
        },
        page_link("bot-pay-plans", PageId::Subscriptions, cx),
    ]
}

/// The payer's Settings page: plans, or usage.
fn page_link(id: &'static str, page: PageId, cx: &mut Context<BotPage>) -> GaugeLink {
    let label = if page == PageId::Usage {
        "Usage in Settings"
    } else {
        "Plans in Settings"
    };
    GaugeLink {
        id: id.into(),
        label: label.into(),
        click: click(cx.listener(move |this: &mut BotPage, _, window, cx| this.open_page(page, window, cx))),
    }
}

fn note(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(palette.muted)
        .child(text.into())
}

/// A pop-up over the strip: its bottom 8px over the chip's top, its right edge on the chip's.
fn pop_layer(pop: impl IntoElement) -> impl IntoElement {
    menu_layer(pop.into_any_element(), Anchor::BottomRight)
}

/// The Overview's Account row: the strip's gauge chip, padded and pulled back so its mark lines up with the column, and
/// the whole row taking a fill on hover. It names what pays itself, so it needs no hover hint.
fn overview_chip(hint: SharedString, open: bool, palette: Palette) -> Stateful<Div> {
    gpui_kit::component::h_flex()
        .id("bot-overview-account")
        .role(Role::Button)
        .aria_label(hint)
        .min_w_0()
        .h(px(GAUGE_HEIGHT))
        .px(px(OVERVIEW_PAD))
        .ml(px(-OVERVIEW_PAD))
        .gap(px(8.))
        .rounded(px(8.))
        .text_size(px(13.))
        .text_color(palette.faint)
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .when(open, |chip| chip.bg(palette.menu_hover))
}

/// A pop-up under the Overview's Account row: its top 4px under the row, its left edge on the row's.
fn drop_layer(pop: impl IntoElement) -> impl IntoElement {
    div().absolute().left(px(-OVERVIEW_PAD)).top(px(GAUGE_HEIGHT)).child(
        deferred(
            anchored()
                .anchor(Anchor::TopLeft)
                .offset(point(px(0.), px(4.)))
                .snap_to_window_with_margin(px(12.))
                .child(pop),
        )
        .with_priority(1),
    )
}

/// Where the gauge sits: the chat's strip, or the Overview's Account row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GaugeAt {
    Strip,
    Overview,
}

/// The Overview's row pads the chip by this much and pulls it back as far, so the mark lines up with the column.
const OVERVIEW_PAD: f32 = 8.;
/// The gauge chip's height (`usage_gauge`).
const GAUGE_HEIGHT: f32 = 26.;
