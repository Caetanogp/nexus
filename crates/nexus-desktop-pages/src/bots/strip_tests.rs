//! The bot's strip is the session's: the model chip opens the session's model panel, and the gauge says who pays.

use gpui_kit::TestAppContext;
use nexus_desktop_services::gateway_call::Verb;
use serde_json::{Value, json};

use super::super::fixture::{Gateway, bot, click, linked};

const BOT: &str = "/v1/bots/bot_a";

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

/// The chip names the bot's model and level; a row of the panel saves that model and nothing else.
#[gpui_kit::test]
fn the_model_chip_opens_the_session_panel_and_a_row_saves_the_model(cx: &mut TestAppContext) {
    let mut sonnet = bot(None);
    sonnet["model"] = json!("claude-sonnet-5-5");
    sonnet["effort"] = json!("high");
    let (page, gateway, cx) = linked(cx, sonnet.clone(), vec![]);
    let mut opus = sonnet.clone();
    opus["model"] = json!("claude-opus-5-5");
    gateway.set(BOT, opus);
    assert!(cx.debug_bounds("bot-model-chip-effort").is_some(), "the level shows");
    click(cx, "bot-model-chip");
    assert!(
        cx.debug_bounds("launch-model-menu").is_some(),
        "the session's panel opens"
    );
    assert!(cx.debug_bounds("launch-mode-default").is_none(), "no permission modes");
    // The panel leaves at once, rather than over its exit animation.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    click(cx, "launch-row-0");
    assert_eq!(patches(&gateway), [json!({ "model": "claude-opus-5-5" })]);
    let model = page.read_with(cx, |page, cx| {
        page.bots.read(cx).bot("bot_a").and_then(|bot| bot.model.clone())
    });
    assert_eq!(
        model.as_deref(),
        Some("claude-opus-5-5"),
        "Gateway's answer keeps the pick"
    );
    // The panel leaves over `motion::MENU_OUT` on the wall clock: its state says it closed.
    assert!(!page.read_with(cx, |page, _| page.models.open), "a pick closes it");
}

/// Who pays sits at the top of the gauge's popover, with the session panel's track; a pick saves it.
#[gpui_kit::test]
fn the_gauge_says_who_pays_and_a_pick_saves_it(cx: &mut TestAppContext) {
    let (_, gateway, cx) = linked(cx, bot(None), vec![]);
    let mut on_plan = bot(None);
    on_plan["pays"] = json!("plan");
    gateway.set(BOT, on_plan);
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
    let (_, _, cx) = linked(cx, company, vec![]);
    click(cx, "bot-pay-gauge");
    assert!(cx.debug_bounds("bot-who-pays").is_some());
    assert!(cx.debug_bounds("bot-pays-plan").is_none(), "no choice");
}
