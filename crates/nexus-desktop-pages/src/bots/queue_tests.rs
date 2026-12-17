//! Messages that wait for the bot sit on its message box, and each is in one place.

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use nexus_desktop_composer::transcript::TranscriptHost;
use nexus_desktop_models::code_blocks::Block;
use serde_json::{Value, json};

use super::super::fixture::{CHAT, bot, card, draw, open};
use super::BotPage;

/// "third" and "second" wait behind "first".
fn busy() -> Vec<Value> {
    vec![
        card("brun_3", "queued", Some("third")),
        card("brun_2", "queued", Some("second")),
        card("brun_1", "running", Some("first")),
    ]
}

fn in_chat(page: &Entity<BotPage>, cx: &mut VisualTestContext) -> Vec<String> {
    page.read_with(cx, |page, _| {
        page.blocks()
            .iter()
            .filter_map(|block| match block {
                Block::User { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    })
}

fn waiting(page: &Entity<BotPage>, cx: &mut VisualTestContext) -> Vec<String> {
    page.read_with(cx, |page, cx| {
        page.queued(cx).into_iter().filter_map(|card| card.message).collect()
    })
}

#[gpui_kit::test]
fn messages_behind_a_run_wait_on_the_box_and_not_in_the_chat(cx: &mut TestAppContext) {
    let (page, _, cx) = open(cx, bot(None), busy());
    assert_eq!(in_chat(&page, cx), ["first"]);
    assert_eq!(waiting(&page, cx), ["second", "third"]);
    let second = cx.debug_bounds("bot-queue-row-brun_2").expect("the row shows");
    let third = cx.debug_bounds("bot-queue-row-brun_3").expect("the row shows");
    assert!(second.origin.y < third.origin.y, "they start in this order");
    assert!(cx.debug_bounds("bot-queue-hold").is_none());
}

#[gpui_kit::test]
fn a_pause_keeps_even_the_next_message_on_the_box(cx: &mut TestAppContext) {
    let cards = vec![card("brun_1", "queued", Some("first"))];
    let (page, _, cx) = open(cx, bot(Some("owner")), cards);
    assert_eq!(in_chat(&page, cx), Vec::<String>::new());
    assert_eq!(waiting(&page, cx), ["first"]);
    assert!(
        cx.debug_bounds("bot-queue-hold").is_some(),
        "the tray says what holds it"
    );
}

#[gpui_kit::test]
fn edit_takes_the_message_back_into_the_box_before_the_draft(cx: &mut TestAppContext) {
    let (page, gateway, cx) = open(cx, bot(None), busy());
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_input("a draft");
    draw(cx);
    let cancel = "/v1/bots/bot_a/runs/brun_2/cancel";
    gateway.set(cancel, card("brun_2", "cancelled", Some("second")));
    let mut left = busy();
    left[1]["status"] = json!("cancelled");
    gateway.set(CHAT, json!({ "runs": left }));
    let edit = cx.debug_bounds("bot-queue-edit-brun_2").expect("Edit shows");
    cx.simulate_click(edit.center(), Default::default());
    draw(cx);
    assert!(gateway.paths().iter().any(|path| path == cancel));
    page.read_with(cx, |page, cx| assert_eq!(page.draft(cx), "second\n\na draft"));
    assert_eq!(waiting(&page, cx), ["third"]);
    assert_eq!(in_chat(&page, cx), ["first"], "a message taken back shows nowhere");
}

#[gpui_kit::test]
fn the_actions_go_where_gateway_cannot_take_a_message_back(cx: &mut TestAppContext) {
    let (page, gateway, cx) = open(cx, bot(None), busy());
    cx.update(|_, cx| cx.set_reduce_motion(true));
    draw(cx);
    gateway.refuse("/v1/bots/bot_a/runs/brun_3/cancel", 404);
    let x = cx.debug_bounds("bot-queue-take-back-brun_3").expect("X shows");
    cx.simulate_click(x.center(), Default::default());
    draw(cx);
    assert_eq!(waiting(&page, cx), ["second", "third"], "nothing is lost");
    assert!(cx.debug_bounds("bot-queue-take-back-brun_2").is_none());
    assert!(cx.debug_bounds("bot-queue-edit-brun_2").is_none());
}
