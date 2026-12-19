//! The usage gauge in a bot's strip, as the session's (board C4). Its popover says who pays at the top, with the
//! choice where the bot has one, then what the payer has left. The rules are in `who_pays.rs`. The popover opens over
//! `MENU_IN` and leaves over `MENU_OUT` (`motion::presence`); with less motion it shows at once.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::{Bot, BotPays};
use nexus_cloud::desktop::BotAccounts;
use nexus_desktop_ui::menu::{MenuTrigger as _, glass_menu_box, menu_divider, menu_label, menu_layer, menu_row};
use nexus_desktop_ui::model_panel_parts::{section, segment, track};
use nexus_desktop_ui::usage_donut::{usage_donut, usage_gauge};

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

    fn toggle_gauge(&mut self, cx: &mut Context<Self>) {
        self.pay.open = !self.pay.open;
        if self.pay.open {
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

    /// Who pays from now on. The popover stays open: what the new payer has left shows under the choice.
    fn pick_payer(&mut self, payer: Payer, cx: &mut Context<Self>) {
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
        if !self.pay.open {
            self.toggle_gauge(cx);
        }
    }

    /// A run's "Use Claude plan": the budget refused it.
    pub(super) fn use_plan(&mut self, cx: &mut Context<Self>) {
        self.pick_payer(Payer::Plan, cx);
    }

    pub(super) fn open_page(&mut self, page: PageId, window: &mut Window, cx: &mut Context<Self>) {
        self.pay.open = false;
        if let Some(open) = self.pay.links.as_ref().map(|links| links.open_page.clone()) {
            open(page, window, cx);
        }
        cx.notify();
    }

    /// The session's usage gauge in the bot's strip (board C4). Its popover says who pays at the top, with the choice
    /// where the bot has one, then what the payer has left. None where the bot runs on the person's own runner, whose
    /// sign-in pays.
    pub(super) fn render_gauge(&mut self, bot: &Bot, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let strip = self.pay_strip(bot, cx)?;
        // A company bot has no gauge of the person's: its ring stays empty, and the popover says who pays.
        let (used, low) = match strip.gauge.unwrap_or(Gauge::Empty) {
            Gauge::Empty => (None, false),
            Gauge::Used { percent, low } => (Some(percent), low),
        };
        let open = self.pay.open;
        let hint: SharedString = match strip.payer {
            Payer::Plan => "Runs on your Claude plan",
            Payer::Budget => "Runs on the Nexus budget",
        }
        .into();
        let gauge = usage_gauge("bot-pay-gauge", hint, open, palette)
            .debug_selector(|| "bot-pay-gauge".into())
            .menu_trigger(
                open,
                cx,
                |this: &Self| this.pay.open,
                |this, _, cx| this.toggle_gauge(cx),
            )
            .child(usage_donut(used, low, palette))
            .children(used.map(|used| format!("{used}%")));
        let budget = self.pay_facts(cx).budget;
        let saving = matches!(
            self.bots.read(cx).saving(&self.id),
            nexus_desktop_models::bots::WriteState::Sending
        );
        let card = crate::motion::presence("bot-pay-gauge-card", open, cx).map(|phase| {
            let body = glass_menu_box("bot-pay-gauge-box", GAUGE_WIDTH, palette)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_gauge(cx)))
                .child(render_who_pays(&strip, saving, palette, cx))
                .child(menu_divider(palette));
            let body = match (strip.payer, strip.gauge) {
                (_, None) => body.child(link("bot-pay-usage", "Usage in Settings", PageId::Usage, palette, cx)),
                (Payer::Plan, _) => self.render_accounts(body, palette, cx),
                (Payer::Budget, _) => render_budget(body, budget.as_ref(), palette, cx),
            };
            pop_layer(phase.menu("bot-pay-gauge-pop", 4., body))
        });
        Some(div().relative().child(gauge).children(card).into_any_element())
    }

    fn close_gauge(&mut self, cx: &mut Context<Self>) {
        if self.pay.open {
            self.pay.open = false;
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

/// What the gauge keeps: its links to the window, whether its popover is open and the accounts last read.
#[derive(Default)]
pub(super) struct PayState {
    pub links: Option<PayLinks>,
    pub open: bool,
    pub accounts: Option<BotAccounts>,
}

/// Who pays, at the top of the gauge's popover: the model panel's segmented track where the bot has a choice, else the
/// payer and why it is fixed. A pick saves for every run from now on.
fn render_who_pays(strip: &Strip, saving: bool, palette: Palette, cx: &mut Context<BotPage>) -> Div {
    let block = v_flex()
        .debug_selector(|| "bot-who-pays".into())
        .px(px(10.))
        .py(px(6.))
        .gap(px(6.))
        .child(section("Who pays", palette));
    if let Some(reason) = strip.locked {
        let payer = match strip.payer {
            Payer::Plan => "Claude plan",
            Payer::Budget => "Nexus budget",
        };
        return block
            .child(div().text_size(px(13.)).text_color(palette.foreground).child(payer))
            .child(note(reason, palette));
    }
    let option = |id: &'static str, icon: Lucide, label: &'static str, payer: Payer, cx: &mut Context<BotPage>| {
        segment(
            id.into(),
            h_flex()
                .gap(px(6.))
                .child(Icon::new(icon).size(px(13.)))
                .child(label)
                .into_any_element(),
            strip.payer == payer,
            palette,
        )
        .debug_selector(move || id.into())
        .when(strip.payer != payer, |button| {
            button.on_click(cx.listener(move |this, _, _, cx| this.pick_payer(payer, cx)))
        })
    };
    block
        .child(
            track(palette)
                .when(saving, |track| track.opacity(0.5))
                .child(option(
                    "bot-pays-plan",
                    Lucide::Sparkles,
                    "Claude plan",
                    Payer::Plan,
                    cx,
                ))
                .child(option(
                    "bot-pays-budget",
                    Lucide::Wallet,
                    "Nexus budget",
                    Payer::Budget,
                    cx,
                )),
        )
        .child(note(who_pays::EVERY_RUN, palette))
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
