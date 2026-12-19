//! The bot's strip is the session's: the model chip opens the session's model panel, and the gauge says who pays.

use std::rc::Rc;

use gpui_kit::{TestAppContext, VisualTestContext};
use nexus_desktop_services::gateway_call::Verb;
use nexus_workbench::agent_models::Model;
use nexus_workbench::event::{Effort, SessionAgent};
use serde_json::{Value, json};

use super::super::composer::ComposerLinks;
use super::super::fixture::{Gateway, bot, draw, open};
use super::super::stash::StashLinks;

const BOT: &str = "/v1/bots/bot_a";

fn model(id: &str, name: &str) -> Model {
    Model {
        id: id.into(),
        name: name.into(),
        efforts: vec![Effort::Low, Effort::High],
        synthetic_default: false,
        resolved_id: None,
        fast: false,
    }
}

/// The page with the window's links: Claude Code lists two models, and nothing is stashed.
fn linked(cx: &mut TestAppContext, bot: Value) -> (Rc<Gateway>, &mut VisualTestContext) {
    let (page, gateway, cx) = open(cx, bot, vec![]);
    let links = ComposerLinks {
        mic: Rc::new(|_, _| None),
        catalog: Rc::new(|agent, _| match agent {
            SessionAgent::Claude => vec![
                model("claude-opus-5-5", "Opus 5.5"),
                model("claude-sonnet-5-5", "Sonnet 5.5"),
            ],
            _ => Vec::new(),
        }),
        stash: StashLinks {
            list: Rc::new(|_| Vec::new()),
            take: Rc::new(|_, _, _| None),
            drop: Rc::new(|_, _| {}),
        },
    };
    page.update(cx, |page, cx| page.set_composer_links(links, cx));
    draw(cx);
    (gateway, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} shows"));
    cx.simulate_click(bounds.center(), Default::default());
    draw(cx);
}

/// What the page PATCHed on the bot.
fn patches(gateway: &Gateway) -> Vec<Value> {
    gateway
        .sent
        .borrow()
        .iter()
        .filter(|(verb, path, _)| *verb == Verb::Patch && path == BOT)
        .filter_map(|(_, _, body)| body.clone())
        .collect()
}

/// The chip names the bot's model and level; a click on a row of the panel saves that model and nothing else.
#[gpui_kit::test]
fn the_model_chip_opens_the_session_panel_and_a_row_saves_the_model(cx: &mut TestAppContext) {
    let mut sonnet = bot(None);
    sonnet["model"] = json!("claude-sonnet-5-5");
    sonnet["effort"] = json!("high");
    let (gateway, cx) = linked(cx, sonnet.clone());
    gateway.set(BOT, json!({ "bot": sonnet }));
    assert!(cx.debug_bounds("bot-model-chip-effort").is_some(), "the level shows");
    click(cx, "bot-model-chip");
    assert!(
        cx.debug_bounds("launch-model-menu").is_some(),
        "the session's panel opens"
    );
    assert!(cx.debug_bounds("launch-mode-default").is_none(), "no permission modes");
    click(cx, "launch-row-0");
    assert_eq!(patches(&gateway), [json!({ "model": "claude-opus-5-5" })]);
    // The panel's state machine (`panel_state.rs`): a click uses the model and keeps the panel open on it.
    assert!(
        cx.debug_bounds("launch-model-menu").is_some(),
        "a click keeps the panel open"
    );
}

/// Who pays sits at the top of the gauge's popover, with the session panel's track; a pick saves it.
#[gpui_kit::test]
fn the_gauge_says_who_pays_and_a_pick_saves_it(cx: &mut TestAppContext) {
    let (gateway, cx) = linked(cx, bot(None));
    gateway.set(BOT, json!({ "bot": bot(None) }));
    click(cx, "bot-pay-gauge");
    assert!(cx.debug_bounds("bot-who-pays").is_some(), "who pays shows");
    click(cx, "bot-pays-plan");
    let pays: Vec<Value> = gateway
        .sent
        .borrow()
        .iter()
        .filter(|(verb, path, _)| *verb == Verb::Patch && path == BOT)
        .filter_map(|(_, _, body)| body.as_ref().map(|body| body["pays"].clone()))
        .collect();
    assert_eq!(pays, [json!("plan")]);
}

/// A company bot runs on the Nexus budget: the popover says so, with no choice.
#[gpui_kit::test]
fn a_company_bot_has_no_choice_of_payer(cx: &mut TestAppContext) {
    let mut company = bot(None);
    company["ownerKind"] = json!("company");
    let (_, cx) = linked(cx, company);
    click(cx, "bot-pay-gauge");
    assert!(cx.debug_bounds("bot-who-pays").is_some());
    assert!(cx.debug_bounds("bot-pays-plan").is_none(), "no choice");
}
