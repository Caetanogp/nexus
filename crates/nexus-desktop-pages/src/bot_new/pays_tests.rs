//! The New bot dialog's gauge: Who pays as the bots' switch, "This bot will run on" with this computer's logins, and
//! Create bot sends the payer picked.

use std::rc::Rc;

use gpui_kit::{AppContext, Entity, TestAppContext, VisualTestContext, px, size};
use nexus_client::bots::BotPays;
use nexus_desktop_models::bots::Bots;
use nexus_desktop_ui::gauge_popover::GaugeBody;
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::PlanUsage;

use super::super::{NewBotForm, NewBotSetup};
use crate::bots::{BotLogin, OnCloud, PayFacts, PayLinks};

fn login(account: Option<&str>, cloud: OnCloud) -> BotLogin {
    BotLogin {
        plan: PlanUsage {
            signed_in: true,
            email: Some(format!("{}@work.dev", account.unwrap_or("me"))),
            ..PlanUsage::signed_out(SessionAgent::Claude, account.map(String::from))
        },
        cloud,
        gauge: None,
    }
}

/// The dialog in a window, its gauge reading two logins that work on Cloud.
fn open(cx: &mut TestAppContext) -> (Entity<NewBotForm>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::Theme(crate::palette::Palette::solid_for(false)));
    });
    let bots = cx.new(|_| Bots::default());
    let facts = PayFacts {
        plans_allowed: Some(true),
        org: "Acme".into(),
        budget: None,
        logins: Some(vec![
            login(None, OnCloud::Ready(String::new())),
            login(Some("a_2"), OnCloud::Ready("c_2".into())),
        ]),
    };
    let setup = NewBotSetup {
        org_name: "Acme".into(),
        admin: true,
        projects: Vec::new(),
        timezone: "UTC".into(),
        catalog: Rc::new(|_, _| Vec::new()),
        first_name: None,
        pay: Some(PayLinks {
            facts: Rc::new(move |_| facts.clone()),
            open_page: Rc::new(|_, _, _| {}),
            limits: Rc::new(|_| GaugeBody::None),
            refresh: Rc::new(|_, _| {}),
            set_up: Rc::new(|_, _, _| {}),
            open_session: Rc::new(|_, _, _| {}),
        }),
    };
    let (form, cx) = cx.add_window_view(|window, cx| NewBotForm::new(bots, setup, window, cx));
    cx.simulate_resize(size(px(1400.), px(900.)));
    draw(cx);
    (form, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} shows"));
    cx.simulate_click(bounds.center(), Default::default());
    draw(cx);
}

fn pays(form: &Entity<NewBotForm>, cx: &mut VisualTestContext) -> Option<BotPays> {
    form.read_with(cx, |form, cx| form.draft(cx).pays)
}

/// The footer's gauge holds Who pays and the logins: Create bot sends the payer, and the login picked is kept for the
/// new bot.
#[gpui_kit::test]
fn the_gauge_picks_who_pays_and_the_login(cx: &mut TestAppContext) {
    let (form, cx) = open(cx);
    assert_eq!(pays(&form, cx), Some(BotPays::Plan), "a person's Claude bot: the plan");
    click(cx, "new-bot-pay-gauge");
    assert!(cx.debug_bounds("new-bot-account-0").is_some(), "This bot will run on");
    click(cx, "new-bot-account-1");
    assert_eq!(
        form.read_with(cx, |form, _| form.pays.account.clone()).as_deref(),
        Some("a_2"),
        "the login is pinned for the new bot"
    );
    click(cx, "new-bot-pays-budget");
    assert_eq!(pays(&form, cx), Some(BotPays::Credits));
    assert!(
        cx.debug_bounds("new-bot-account-0").is_none(),
        "the budget has no logins"
    );
}

/// A company bot runs on the organization's budget: Who pays is a fact, with no switch.
#[gpui_kit::test]
fn a_company_bot_runs_on_the_budget(cx: &mut TestAppContext) {
    let (form, cx) = open(cx);
    form.update(cx, |form, cx| {
        form.company = true;
        cx.notify();
    });
    draw(cx);
    assert_eq!(pays(&form, cx), Some(BotPays::Credits));
    click(cx, "new-bot-pay-gauge");
    assert!(cx.debug_bounds("new-bot-pays-plan").is_none(), "no choice");
}

/// A login picked before the bot runs on the budget is not saved for it: ticking company after the pick sends the
/// budget, so the new bot keeps no login.
#[gpui_kit::test]
fn a_login_picked_then_company_is_not_saved(cx: &mut TestAppContext) {
    let (form, cx) = open(cx);
    click(cx, "new-bot-pay-gauge");
    click(cx, "new-bot-account-1");
    let saved =
        |form: &Entity<NewBotForm>, cx: &mut VisualTestContext| form.read_with(cx, |form, cx| form.account_to_save(cx));
    assert_eq!(
        saved(&form, cx).as_deref(),
        Some("a_2"),
        "the plan keeps the login picked"
    );
    form.update(cx, |form, cx| {
        form.company = true;
        cx.notify();
    });
    draw(cx);
    assert_eq!(pays(&form, cx), Some(BotPays::Credits));
    assert_eq!(saved(&form, cx), None, "the budget saves no login");
}
