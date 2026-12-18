//! The who-pays strip under a bot's message box: the payer, which opens the "Who pays" menu, and the gauge, which
//! opens what the payer has left. The rules are in `who_pays.rs`. Both pop-ups open over `MENU_IN` and leave over
//! `MENU_OUT` (`motion::presence`); with less motion they show at once.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::{Bot, BotPays};
use nexus_cloud::desktop::BotAccounts;
use nexus_desktop_ui::menu::{MenuTrigger as _, glass_menu_box, menu_divider, menu_label, menu_layer, menu_row};
use nexus_desktop_ui::tooltip::Tip as _;
use nexus_desktop_ui::usage_donut::usage_donut;

use super::BotPage;
use super::who_pays::{self, AccountRow, BudgetWords, Gauge, PayFacts, Payer, Strip};
use crate::PageId;
use crate::palette::Palette;

/// Opens a Settings page from the strip's pop-ups.
pub type OpenPage = Rc<dyn Fn(PageId, &mut Window, &mut App)>;

/// What the page reads from the window that shows it. The page reads the facts each time it draws, so a budget or
/// plan setting that changes under an open page shows at once.
#[derive(Clone)]
pub struct PayLinks {
    pub facts: Rc<dyn Fn(&App) -> PayFacts>,
    pub open_page: OpenPage,
    /// Opens a run's session from History's details.
    pub open_session: super::history::OpenSession,
}

/// Which pop-up of the strip is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pop {
    Payer,
    Gauge,
}

const MENU_WIDTH: f32 = 260.;
const GAUGE_WIDTH: f32 = 300.;

impl BotPage {
    /// Where the strip reads plans and the person's budget, and how its links open Settings. Reads the bot's accounts
    /// too: the gauge shows this computer's plan only while the bot runs on the main account.
    pub fn set_pay_links(&mut self, links: PayLinks, cx: &mut Context<Self>) {
        self.pay.links = Some(links);
        self.read_accounts(cx);
    }

    /// The strip for `bot` now.
    pub(super) fn pay_strip(&self, bot: &Bot, cx: &App) -> Option<Strip> {
        let picked = self.pay.accounts.as_ref().map(|accounts| accounts.picked.as_str());
        who_pays::strip(bot, &self.pay_facts(cx), picked)
    }

    /// What the window knows now about plans and the person's budget. Nothing known without links.
    pub(super) fn pay_facts(&self, cx: &App) -> PayFacts {
        self.pay
            .links
            .as_ref()
            .map(|links| (links.facts)(cx))
            .unwrap_or_default()
    }

    fn toggle_pop(&mut self, pop: Pop, cx: &mut Context<Self>) {
        self.pay.pop = (self.pay.pop != Some(pop)).then_some(pop);
        if self.pay.pop == Some(Pop::Gauge) {
            self.read_accounts(cx);
        }
        cx.notify();
    }

    /// Read the Claude accounts the bot can run on, off the window's thread (the keychain can be slow).
    fn read_accounts(&mut self, cx: &mut Context<Self>) {
        let Some(cloud) = nexus_desktop_sessions::cloud::get() else {
            return;
        };
        let bot = self.id.clone();
        let read = nexus_desktop_sessions::code_run::runtime().spawn_blocking(move || cloud.bot_accounts(&bot));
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

    fn pick_payer(&mut self, payer: Payer, cx: &mut Context<Self>) {
        self.pay.pop = None;
        let pays = match payer {
            Payer::Plan => BotPays::Plan,
            Payer::Budget => BotPays::Credits,
        };
        let id = self.id.clone();
        self.bots.update(cx, |bots, cx| bots.set_pays(&id, pays, cx));
    }

    fn pick_account(&mut self, account: String, cx: &mut Context<Self>) {
        let Some(cloud) = nexus_desktop_sessions::cloud::get() else {
            return;
        };
        if let Some(accounts) = self.pay.accounts.as_mut() {
            accounts.picked = account.clone();
        }
        let bot = self.id.clone();
        let saved =
            nexus_desktop_sessions::code_run::runtime().spawn_blocking(move || cloud.set_bot_account(&bot, &account));
        cx.spawn(async move |this, cx| {
            let failed = match saved.await {
                Ok(Ok(())) => return,
                Ok(Err(error)) => error,
                Err(error) => error.to_string(),
            };
            let _ = this.update(cx, |this, cx| {
                // Read again: the pick shown is the one saved.
                eprintln!("nexus-desktop: bot account pick: {failed}");
                this.read_accounts(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// A run's "Switch account": the gauge's account list.
    pub(super) fn open_accounts(&mut self, cx: &mut Context<Self>) {
        if self.pay.pop != Some(Pop::Gauge) {
            self.toggle_pop(Pop::Gauge, cx);
        }
    }

    /// A run's "Use Claude plan": the budget refused it.
    pub(super) fn use_plan(&mut self, cx: &mut Context<Self>) {
        self.pick_payer(Payer::Plan, cx);
    }

    pub(super) fn open_page(&mut self, page: PageId, window: &mut Window, cx: &mut Context<Self>) {
        self.pay.pop = None;
        if let Some(open) = self.pay.links.as_ref().map(|links| links.open_page.clone()) {
            open(page, window, cx);
        }
        cx.notify();
    }

    /// The strip, right under the message box. None where the bot has no choice to show (its own runner).
    pub(super) fn render_pay_strip(
        &mut self,
        bot: &Bot,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let strip = self.pay_strip(bot, cx)?;
        let saving = matches!(
            self.bots.read(cx).saving(&self.id),
            nexus_desktop_models::bots::WriteState::Sending
        );
        let payer = self.render_payer(&strip, saving, palette, cx);
        let gauge = strip.gauge.map(|gauge| self.render_gauge(&strip, gauge, palette, cx));
        Some(
            h_flex()
                .debug_selector(|| "bot-pay-strip".into())
                .w_full()
                .justify_end()
                .pt(px(6.))
                .gap(px(4.))
                .child(payer)
                .children(gauge)
                .into_any_element(),
        )
    }

    fn render_payer(&mut self, strip: &Strip, saving: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let (icon, label) = match strip.payer {
            Payer::Plan => (Lucide::Sparkles, "Claude plan"),
            Payer::Budget => (Lucide::Wallet, "Nexus budget"),
        };
        let chip = chip("bot-payer", palette)
            .child(Icon::new(icon).size(px(13.)).text_color(palette.muted))
            .child(label)
            .when(saving, |chip| chip.opacity(0.5));
        if let Some(reason) = strip.locked {
            return chip.tip_disabled(reason).into_any_element();
        }
        let open = self.pay.pop == Some(Pop::Payer);
        let chip = chip
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover))
            .when(open, |chip| chip.bg(palette.hover))
            .child(Icon::new(Lucide::ChevronDown).size(px(12.)).text_color(palette.faint))
            .menu_trigger(
                open,
                cx,
                |this: &Self| this.pay.pop == Some(Pop::Payer),
                |this, _, cx| this.toggle_pop(Pop::Payer, cx),
            );
        let menu = crate::motion::presence("bot-payer-menu", open, cx).map(|phase| {
            let current = strip.payer;
            let row = |id: &'static str, label: &'static str, payer: Payer, cx: &mut Context<Self>| {
                menu_row(id, label.into(), None, current == payer, palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_payer(payer, cx)))
            };
            let body = glass_menu_box("bot-payer-menu-box", MENU_WIDTH, palette)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_pop(Pop::Payer, cx)))
                .child(menu_label("Who pays", palette))
                .child(row("bot-pays-plan", "Claude plan", Payer::Plan, cx))
                .child(row("bot-pays-budget", "Nexus budget", Payer::Budget, cx))
                .child(menu_divider(palette))
                .child(
                    menu_row("bot-pays-link", "Link a plan…".into(), None, false, palette)
                        .on_click(cx.listener(|this, _, window, cx| this.open_page(PageId::Cloud, window, cx))),
                )
                .child(note(who_pays::EVERY_RUN, palette).px(px(10.)).py(px(6.)));
            pop_layer(phase.menu("bot-payer-menu-pop", 4., body))
        });
        div().relative().child(chip).children(menu).into_any_element()
    }

    fn render_gauge(&mut self, strip: &Strip, gauge: Gauge, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let (used, low) = match gauge {
            Gauge::Empty => (None, false),
            Gauge::Used { percent, low } => (Some(percent), low),
        };
        let open = self.pay.pop == Some(Pop::Gauge);
        let chip = chip("bot-pay-gauge", palette)
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover))
            .when(open, |chip| chip.bg(palette.hover))
            .child(usage_donut(used, low, palette))
            .children(used.map(|used| format!("{used}%")))
            .menu_trigger(
                open,
                cx,
                |this: &Self| this.pay.pop == Some(Pop::Gauge),
                |this, _, cx| this.toggle_pop(Pop::Gauge, cx),
            );
        let payer = strip.payer;
        let budget = self.pay_facts(cx).budget;
        let card = crate::motion::presence("bot-pay-gauge-card", open, cx).map(|phase| {
            let body = glass_menu_box("bot-pay-gauge-box", GAUGE_WIDTH, palette)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_pop(Pop::Gauge, cx)));
            let body = match payer {
                Payer::Plan => self.render_accounts(body, palette, cx),
                Payer::Budget => render_budget(body, budget.as_ref(), palette, cx),
            };
            pop_layer(phase.menu("bot-pay-gauge-pop", 4., body))
        });
        div().relative().child(chip).children(card).into_any_element()
    }

    fn close_pop(&mut self, pop: Pop, cx: &mut Context<Self>) {
        if self.pay.pop == Some(pop) {
            self.pay.pop = None;
            cx.notify();
        }
    }

    /// The plan's accounts: the one the bot runs on is checked; a click picks another for its next run.
    fn render_accounts(&self, body: Stateful<Div>, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let rows = self.pay.accounts.as_ref().map(who_pays::account_rows);
        // The main account's usage, as the session gauge's hover says it. Another account has no sign-in here.
        let picked_main = self
            .pay
            .accounts
            .as_ref()
            .is_none_or(|accounts| accounts.picked.is_empty());
        let detail = self.pay_facts(cx).plan.filter(|_| picked_main).map(|plan| plan.detail);
        let body = body
            .children(detail.map(|detail| note(detail, palette).px(px(10.)).py(px(6.))))
            .child(menu_label("This bot runs on", palette));
        let body = match rows.as_deref() {
            None => body.child(note("Reading your accounts…", palette).px(px(10.)).py(px(6.))),
            Some([]) => body.child(
                note("No Claude account is saved for cloud machines.", palette)
                    .px(px(10.))
                    .py(px(6.)),
            ),
            // One account: its name, with nothing to pick.
            Some([only]) => body.child(account_name(only, palette)),
            Some(rows) => body
                .children(rows.iter().map(|row| {
                    let id = row.id.clone();
                    menu_row(
                        SharedString::from(format!("bot-account-{}", row.id)),
                        row.name.clone().into(),
                        None,
                        row.picked,
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_account(id.clone(), cx)))
                }))
                .child(note(who_pays::PICK_ONLY, palette).px(px(10.)).py(px(6.))),
        };
        body.child(menu_divider(palette))
            .child(link(
                "bot-pay-accounts",
                "Add or manage accounts…",
                PageId::Cloud,
                palette,
                cx,
            ))
            .child(link(
                "bot-pay-plans",
                "Plans in Settings",
                PageId::Subscriptions,
                palette,
                cx,
            ))
    }
}

/// What the strip keeps: its links to the window, the open pop-up and the accounts last read.
#[derive(Default)]
pub(super) struct PayState {
    pub links: Option<PayLinks>,
    pub pop: Option<Pop>,
    pub accounts: Option<BotAccounts>,
}

/// The person's own budget: what is used of it and when it resets.
fn render_budget(
    body: Stateful<Div>,
    budget: Option<&BudgetWords>,
    palette: Palette,
    cx: &mut Context<BotPage>,
) -> Stateful<Div> {
    let body = body.child(menu_label("Nexus Gateway", palette));
    let body = match budget {
        None => body.child(note("Reading your budget…", palette).px(px(10.)).py(px(6.))),
        Some(budget) => body.child(
            v_flex()
                .px(px(10.))
                .py(px(6.))
                .gap(px(6.))
                .child(
                    h_flex()
                        .gap(px(4.))
                        .text_size(px(12.))
                        .text_color(palette.muted)
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(palette.foreground)
                                .child(budget.figure.clone()),
                        )
                        .child(budget.rest.clone()),
                )
                .children(budget.used_share.map(|share| bar(share, palette)))
                .child(note(budget.caption.clone(), palette))
                .child(note("Provider plan allowances are separate.", palette)),
        ),
    };
    body.child(menu_divider(palette))
        .child(link("bot-pay-usage", "Usage in Settings", PageId::Usage, palette, cx))
}

fn account_name(row: &AccountRow, palette: Palette) -> Div {
    div()
        .px(px(10.))
        .py(px(6.))
        .text_size(px(13.5))
        .text_color(palette.foreground)
        .child(row.name.clone())
}

/// A share used, as a thin bar over its track.
fn bar(share: f32, palette: Palette) -> Div {
    let share = share.clamp(0., 1.);
    let fill = if share * 100. >= who_pays::LOW_AT as f32 {
        palette.warning
    } else {
        palette.muted
    };
    div()
        .w_full()
        .h(px(4.))
        .rounded(px(2.))
        .bg(palette.border)
        .child(div().h_full().w(relative(share)).rounded(px(2.)).bg(fill))
}

fn chip(id: &'static str, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .h(px(24.))
        .px(px(8.))
        .gap(px(6.))
        .rounded(px(6.))
        .text_size(px(12.))
        .text_color(palette.muted)
}

fn note(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(palette.muted)
        .child(text.into())
}

fn link(
    id: &'static str,
    text: &'static str,
    page: PageId,
    palette: Palette,
    cx: &mut Context<BotPage>,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(10.))
        .py(px(4.))
        .text_size(px(12.))
        .text_color(palette.muted)
        .cursor_pointer()
        .hover(|style| style.text_color(palette.foreground))
        .child(text)
        .on_click(cx.listener(move |this, _, window, cx| this.open_page(page, window, cx)))
}

/// A pop-up over the strip: its bottom 8px over the chip's top, its right edge on the chip's.
fn pop_layer(pop: impl IntoElement) -> impl IntoElement {
    menu_layer(pop.into_any_element(), Anchor::BottomRight)
}
