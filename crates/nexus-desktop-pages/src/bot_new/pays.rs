//! The New bot dialog's gauge, in its footer beside the model chip (design page "Who pays lives in the gauge", board
//! S4; "Bots pick a plan the desktop way", board O2). It is the bot page's gauge: Who pays as the bots' two-option
//! switch, then "This bot will run on" with this computer's logins, or the budget. Create bot sends the payer; the
//! login picked is saved for the new bot once Gateway made it.

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::{Bot, BotOwnerKind, BotPays, BotRunsOn};
use nexus_desktop_ui::gauge_popover::{
    GaugeBody, GaugeLink, GaugeLook, Payer as GaugePayer, WhoPays, click, gauge_mark, gauge_popover, mark_for,
};
use nexus_desktop_ui::menu::{MenuTrigger as _, glass_menu_box};
use nexus_desktop_ui::usage_donut::usage_gauge;
use nexus_task::SpawnBoxed;

use super::NewBotForm;
use super::model::{agent_key, over_dialog};
use crate::PageId;
use crate::bots::PayLinks;
use crate::bots::pay_strip::{budget_card, login_rows, pay_reasons, pay_segments};
use crate::bots::who_pays::{self, Gauge, Lock, PayFacts, Payer, Strip};
use crate::palette::Palette;

/// The popover's width, as the bot page's gauge.
const GAUGE_WIDTH: f32 = 320.;

/// What the footer's gauge keeps until Create bot.
#[derive(Default)]
pub(super) struct NewPays {
    pub links: Option<PayLinks>,
    pub open: bool,
    /// The person's pick. None: the plan, where the bot can run on one.
    pub payer: Option<Payer>,
    /// The login picked, to pin for the bot (`""`: the agent's own). None: the bot follows new sessions.
    pub account: Option<String>,
}

impl NewBotForm {
    fn pay_facts(&self, cx: &App) -> PayFacts {
        self.pays
            .links
            .as_ref()
            .map(|links| (links.facts)(cx))
            .unwrap_or_default()
    }

    /// The bot as the gauge's rules read it: its owner, its agent and the payer picked, on a cloud machine.
    fn pay_bot(&self) -> Bot {
        Bot {
            owner_kind: if self.company {
                BotOwnerKind::Company
            } else {
                BotOwnerKind::Person
            },
            agent: agent_key(self.picked.agent).unwrap_or("claude").into(),
            pays: Some(match self.pays.payer.unwrap_or(Payer::Plan) {
                Payer::Plan => BotPays::Plan,
                Payer::Budget => BotPays::Credits,
            }),
            runs_on: BotRunsOn::Cloud,
            ..Bot::default()
        }
    }

    fn pay_strip(&self, cx: &App) -> Option<Strip> {
        who_pays::strip(&self.pay_bot(), &self.pay_facts(cx), self.pays.account.as_deref())
    }

    /// What Create bot sends as the payer. None without the window's links: Gateway's default.
    pub(super) fn draft_pays(&self, cx: &App) -> Option<BotPays> {
        self.pays.links.as_ref()?;
        Some(match self.pay_strip(cx)?.payer {
            Payer::Plan => BotPays::Plan,
            Payer::Budget => BotPays::Credits,
        })
    }

    /// The login picked, to pin for the new bot. None while it follows new sessions, and when Create bot sends the
    /// budget (picked, a company bot, or an agent with no plan): that bot never runs on a login.
    fn account_to_save(&self, cx: &App) -> Option<String> {
        if matches!(self.draft_pays(cx), Some(BotPays::Credits)) {
            return None;
        }
        self.pays.account.clone()
    }

    /// Pins the login picked for bot `id`, once Gateway made it.
    pub(super) fn save_account(&self, id: &str, cx: &App) {
        let Some(login) = self.account_to_save(cx) else {
            return;
        };
        let Some(cloud) = nexus_desktop_sessions::cloud::get() else {
            return;
        };
        let bot = id.to_string();
        nexus_desktop_sessions::code_run::runtime().spawn_blocking_boxed(move || {
            if let Err(error) = cloud.set_bot_login(&bot, Some(&login)) {
                eprintln!("nexus-desktop: new bot account: {error}");
            }
        });
    }

    fn toggle_pays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pays.open = !self.pays.open;
        if self.pays.open {
            self.models.open = false;
            self.open = None;
            if let Some(refresh) = self.pays.links.as_ref().map(|links| links.refresh.clone()) {
                refresh(window, cx);
            }
        }
        cx.notify();
    }

    fn pick_new_payer(&mut self, payer: Payer, cx: &mut Context<Self>) {
        self.pays.payer = Some(payer);
        cx.notify();
    }

    fn pick_new_account(&mut self, account: String, cx: &mut Context<Self>) {
        self.pays.account = Some(account);
        cx.notify();
    }

    fn open_settings(&mut self, page: PageId, window: &mut Window, cx: &mut Context<Self>) {
        self.pays.open = false;
        if let Some(open) = self.pays.links.as_ref().map(|links| links.open_page.clone()) {
            open(page, window, cx);
        }
        cx.notify();
    }

    /// The footer's gauge, with its popover over it while open. None without the window's links.
    pub(super) fn render_pays(&mut self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        self.pays.links.as_ref()?;
        let bot = self.pay_bot();
        let facts = self.pay_facts(cx);
        let strip = who_pays::strip(&bot, &facts, self.pays.account.as_deref())?;
        let (used, low) = match strip.gauge.unwrap_or(Gauge::Empty) {
            Gauge::Empty => (None, false),
            Gauge::Used { percent, low } => (Some(percent), low),
        };
        let payer = match strip.payer {
            Payer::Plan => GaugePayer::Plan {
                logins: facts.logins.as_ref().map_or(0, Vec::len).max(2),
            },
            Payer::Budget => GaugePayer::Budget,
        };
        let hint: SharedString = match strip.payer {
            Payer::Plan => format!("Runs on your {}", who_pays::plan_name(&bot)),
            Payer::Budget => format!("Runs on the {}", who_pays::budget_name(&facts.org)),
        }
        .into();
        let open = self.pays.open;
        let gauge = usage_gauge("new-bot-pay-gauge", hint, open, palette)
            .debug_selector(|| "new-bot-pay-gauge".into())
            .menu_trigger(
                open,
                cx,
                |this: &Self| this.pays.open,
                |this, window, cx| this.toggle_pays(window, cx),
            )
            .child(gauge_mark(mark_for(payer), used, low, palette))
            .children(used.map(|used| format!("{used}%")));
        let card = crate::motion::presence("new-bot-pay-card", open, cx).map(|phase| {
            let look = self.pay_look(&bot, &strip, &facts, palette, cx);
            let body = glass_menu_box("new-bot-pay-box", GAUGE_WIDTH, palette)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    if this.pays.open {
                        this.pays.open = false;
                        cx.notify();
                    }
                }))
                .child(gauge_popover(look, palette));
            over_dialog(phase.menu("new-bot-pay-pop", 4., body).into_any_element())
        });
        Some(div().relative().min_w_0().child(gauge).children(card))
    }

    /// Who pays, then the logins the bot will run on, or the budget.
    fn pay_look(
        &self,
        bot: &Bot,
        strip: &Strip,
        facts: &PayFacts,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> GaugeLook {
        let who_pays = if strip.locked == Some(Lock::Company) {
            WhoPays::Fact {
                name: who_pays::budget_name(&facts.org).into(),
                note: None,
                reasons: pay_reasons(bot, strip, &facts.org, palette),
            }
        } else {
            let pick = |payer: Payer| {
                Some(click(cx.listener(move |this: &mut Self, _, _, cx| {
                    this.pick_new_payer(payer, cx)
                })))
            };
            WhoPays::Switch {
                options: pay_segments(bot, strip, &facts.org, "new-bot-pays", &pick),
                reasons: pay_reasons(bot, strip, &facts.org, palette),
            }
        };
        let link = |id: &'static str, label: &'static str, page: PageId, cx: &mut Context<Self>| GaugeLink {
            id: id.into(),
            label: label.into(),
            click: click(cx.listener(move |this: &mut Self, _, window, cx| this.open_settings(page, window, cx))),
        };
        let (body, links) = match (strip.locked, strip.payer) {
            (Some(Lock::Company), _) => (GaugeBody::None, Vec::new()),
            (_, Payer::Budget) => (GaugeBody::Budget(budget_card(facts)), Vec::new()),
            (_, Payer::Plan) => {
                let set_up = self.pays.links.as_ref().map(|links| links.set_up.clone());
                let pick = |id: String| {
                    click(cx.listener(move |this: &mut Self, _, _, cx| this.pick_new_account(id.clone(), cx)))
                };
                let rows = login_rows(facts, self.pays.account.as_deref(), "new-bot-account", set_up, &pick);
                let body = GaugeBody::Rows {
                    heading: "This bot will run on".into(),
                    rows,
                    after: Vec::new(),
                };
                (
                    body,
                    vec![link(
                        "new-bot-pay-accounts",
                        "Add or manage accounts…",
                        PageId::Agents,
                        cx,
                    )],
                )
            }
        };
        GaugeLook {
            who_pays,
            body,
            // Who pays picks the new bot's payer: its budget shows only as its own body, never under a plan's.
            nexus: None,
            facts: Vec::new(),
            links,
        }
    }
}

#[cfg(test)]
#[path = "pays_tests.rs"]
mod tests;
