//! The bot's strip is the session's: the model chip opens the session's model panel, and the gauge says who pays.

use gpui_kit::TestAppContext;
use nexus_desktop_new_session::form::LaunchRow;
use nexus_desktop_new_session::host::ModelPanelHost as _;
use nexus_desktop_new_session::model_detail::DetailPick;
use nexus_desktop_services::gateway_call::Verb;
use nexus_workbench::event::SessionAgent;
use serde_json::{Value, json};

use super::super::fixture::{Gateway, bot, card, click, draw, linked};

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

/// The panel lists every agent's models, as New bot's does: a row of another agent saves that agent and its model in
/// one PATCH, and the bot runs on that agent from then on.
#[gpui_kit::test]
fn a_row_of_another_agent_moves_the_bot_to_that_agent(cx: &mut TestAppContext) {
    let (page, gateway, cx) = linked(cx, bot(None), vec![]);
    let mut on_codex = bot(None);
    on_codex["agent"] = json!("codex");
    on_codex["model"] = json!("gpt-6.3-astra");
    gateway.set(BOT, on_codex);
    click(cx, "bot-model-chip");
    // Claude Code's two models, then Codex's one.
    click(cx, "launch-row-2");
    assert_eq!(
        patches(&gateway),
        [json!({ "agent": "codex", "model": "gpt-6.3-astra" })]
    );
    let agent = page.read_with(cx, |page, cx| {
        page.bots.read(cx).bot("bot_a").map(|bot| bot.agent.clone())
    });
    assert_eq!(agent.as_deref(), Some("codex"), "the chip follows the agent");
}

/// Speed picked on another agent's row moves the bot to that agent and model in the same PATCH, so one answer keeps
/// or undoes all three.
#[gpui_kit::test]
fn speed_on_another_agents_row_moves_the_bot_in_one_patch(cx: &mut TestAppContext) {
    let (page, gateway, cx) = linked(cx, bot(None), vec![]);
    let mut on_codex = bot(None);
    on_codex["agent"] = json!("codex");
    on_codex["model"] = json!("gpt-6.3-astra");
    on_codex["fast"] = json!(true);
    gateway.set(BOT, on_codex);
    let row = LaunchRow {
        agent: SessionAgent::Codex,
        model: Some("gpt-6.3-astra".into()),
    };
    page.update(cx, |page, cx| page.pick_detail(row, DetailPick::Fast(true), cx));
    draw(cx);
    assert_eq!(
        patches(&gateway),
        [json!({ "agent": "codex", "model": "gpt-6.3-astra", "fast": true })]
    );
    let saved = page.read_with(cx, |page, cx| {
        page.bots
            .read(cx)
            .bot("bot_a")
            .map(|bot| (bot.agent.clone(), bot.model.clone(), bot.fast))
    });
    assert_eq!(saved, Some(("codex".into(), Some("gpt-6.3-astra".into()), Some(true))));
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

/// A run that needs the person's decision puts the session's "Waiting for you" pill at the strip's left end; a run at
/// work does not.
#[gpui_kit::test]
fn a_run_that_needs_a_decision_shows_waiting_for_you(cx: &mut TestAppContext) {
    let cards = vec![
        card("r2", "needs_decision", Some("merge it")),
        card("r1", "done", Some("check CI")),
    ];
    let (_, _, cx) = linked(cx, bot(None), cards);
    let pill = cx.debug_bounds("bot-activity").expect("the pill shows");
    let right = cx.debug_bounds("bot-strip-right").expect("the strip's right shows");
    assert!(pill.right() <= right.left(), "at the left end");
}

#[gpui_kit::test]
fn a_run_at_work_is_not_waiting(cx: &mut TestAppContext) {
    let (_, _, cx) = linked(cx, bot(None), vec![card("r1", "running", Some("check CI"))]);
    assert!(cx.debug_bounds("bot-activity").is_none());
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
