//! The bot page's message box is the session's composer, with what a bot can honour.

use gpui_kit::{TestAppContext, px};
use nexus_desktop_core::chat_width::{GUTTERS, STANDARD_PX};
use serde_json::json;

use super::super::fixture::{CHAT, MESSAGES, bot, card, draw, open, press};

#[gpui_kit::test]
fn the_box_is_the_session_composer_in_its_column(cx: &mut TestAppContext) {
    let (_, _, cx) = open(cx, bot(None), vec![card("brun_1", "done", Some("hi"))]);
    let surface = cx.debug_bounds("composer-surface").expect("the session's composer box");
    let dock = cx.debug_bounds("bot-chat-dock").expect("the dock");
    let column = cx.debug_bounds("bot-chat-column").expect("the chat's column");
    // The window is 1400 wide: the chat keeps the session's centred width, and no longer spans it.
    assert_eq!(dock.size.width, px(STANDARD_PX + GUTTERS));
    assert_eq!(column.size.width, dock.size.width);
    assert_eq!(dock.center().x, px(700.));
    assert_eq!(column.center().x, dock.center().x, "the chat sits over its composer");
    assert!(surface.size.width <= px(STANDARD_PX));
}

/// The one-line box stacks once its text wraps, as the session's, and is one line again once the text is gone.
#[gpui_kit::test]
fn the_box_stacks_once_its_text_wraps(cx: &mut TestAppContext) {
    crate::paths::set_minimal_composer_in_memory(true);
    let (page, _, cx) = open(cx, bot(None), vec![]);
    cx.simulate_input("triage");
    draw(cx);
    assert!(
        cx.debug_bounds("composer-line").is_some(),
        "one line of text keeps the line"
    );

    cx.simulate_input(&" today's issues".repeat(20));
    draw(cx);
    assert!(
        cx.debug_bounds("composer-line").is_none(),
        "wrapped text leaves the line"
    );
    let input = cx.debug_bounds("composer-input").expect("the text");
    let row = cx.debug_bounds("composer-stacked-row").expect("the buttons' row");
    assert!(row.top() >= input.bottom(), "the buttons sit under the text");

    page.update_in(cx, |page, window, cx| {
        let input = page.composer.as_ref().expect("the box").input.clone();
        input.update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    });
    draw(cx);
    assert!(
        cx.debug_bounds("composer-line").is_some(),
        "empty, it is one line again"
    );
}

#[gpui_kit::test]
fn enter_sends_and_the_box_empties_once_the_message_landed(cx: &mut TestAppContext) {
    let (page, gateway, cx) = open(cx, bot(None), vec![]);
    cx.simulate_input("triage today's issues");
    draw(cx);
    gateway.set(MESSAGES, card("brun_1", "queued", Some("triage today's issues")));
    press(cx, "enter");
    draw(cx);
    assert_eq!(gateway.messages(), ["triage today's issues"]);
    page.read_with(cx, |page, cx| assert_eq!(page.draft(cx), ""));
}

#[gpui_kit::test]
fn a_failed_message_stays_in_the_box(cx: &mut TestAppContext) {
    let (page, gateway, cx) = open(cx, bot(None), vec![]);
    cx.simulate_input("hello");
    gateway.unset(MESSAGES);
    press(cx, "enter");
    draw(cx);
    assert_eq!(gateway.messages().len(), 1);
    page.read_with(cx, |page, cx| assert_eq!(page.draft(cx), "hello"));
}

#[gpui_kit::test]
fn an_empty_box_sends_nothing(cx: &mut TestAppContext) {
    let (_, gateway, cx) = open(cx, bot(None), vec![]);
    press(cx, "enter");
    draw(cx);
    assert_eq!(gateway.messages(), Vec::<String>::new());
}

/// While a run is live, Send queues the message, as a session's Send does while a turn runs, and the placeholder says
/// so. Once the runs end it reads "Message {name}" again.
#[gpui_kit::test]
fn while_a_run_is_live_send_queues_the_message(cx: &mut TestAppContext) {
    let (page, gateway, cx) = open(cx, bot(None), vec![card("brun_1", "running", Some("first"))]);
    let placeholder = |cx: &mut gpui_kit::VisualTestContext| {
        page.read_with(cx, |page, _| {
            page.composer.as_ref().expect("the box").placeholder.clone()
        })
    };
    assert_eq!(placeholder(cx), "Enter queues for after this run");
    // Send slides in: with less motion it is in its final place when the click lands.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_input("second");
    draw(cx);
    assert!(cx.debug_bounds("bot-chat-queue").is_none(), "no Queue pill");
    let send = cx.debug_bounds("bot-chat-send").expect("Send shows");
    gateway.set(MESSAGES, card("brun_2", "queued", Some("second")));
    gateway.set(
        CHAT,
        json!({ "runs": [card("brun_2", "queued", Some("second")), card("brun_1", "running", Some("first"))] }),
    );
    cx.simulate_click(send.center(), Default::default());
    draw(cx);
    assert_eq!(gateway.messages(), ["second"]);

    gateway.set(
        CHAT,
        json!({ "runs": [card("brun_2", "done", Some("second")), card("brun_1", "done", Some("first"))] }),
    );
    page.update(cx, |page, cx| {
        let id = page.id.clone();
        page.bots.update(cx, |bots, cx| bots.open_chat(&id, cx));
    });
    draw(cx);
    assert!(placeholder(cx).starts_with("Message "), "{}", placeholder(cx));
}

#[gpui_kit::test]
fn a_paused_bot_keeps_the_text_and_sends_nothing(cx: &mut TestAppContext) {
    let (page, gateway, cx) = open(cx, bot(Some("owner")), vec![]);
    cx.simulate_input("do it now");
    press(cx, "enter");
    draw(cx);
    assert_eq!(gateway.messages(), Vec::<String>::new());
    page.read_with(cx, |page, cx| assert_eq!(page.draft(cx), "do it now"));
}

#[gpui_kit::test]
fn up_recalls_what_was_sent_and_shift_enter_continues_a_list(cx: &mut TestAppContext) {
    let cards = vec![
        card("brun_2", "done", Some("- newest")),
        card("brun_1", "done", Some("oldest")),
    ];
    let (page, gateway, cx) = open(cx, bot(None), cards);
    cx.simulate_keystrokes("up up");
    draw(cx);
    page.read_with(cx, |page, cx| assert_eq!(page.draft(cx), "oldest"));
    cx.simulate_keystrokes("down shift-enter");
    draw(cx);
    page.read_with(cx, |page, cx| assert_eq!(page.draft(cx), "- newest\n- "));
    assert_eq!(gateway.messages(), Vec::<String>::new());
}
