//! Taking back a message that waits for its bot. Shares `bots_tests.rs`'s fake Gateway.

use gpui_kit::TestAppContext;
use nexus_client::bots::BotRunStatus;
use nexus_client::error::CoreError;
use serde_json::{Value, json};

use super::*;

const SESSIONS: &str = "/v1/bots/bot_a/sessions";
const SESSION: &str = "/v1/bots/bot_a/sessions/bss_1";
const CANCEL: &str = "/v1/bots/bot_a/runs/brun_2/cancel";

fn card(id: &str, status: &str, text: &str) -> Value {
    json!({
        "id": id, "botId": "bot_a", "status": status, "queuedAt": "2026-12-12T12:00:00Z", "message": text,
        "botSessionId": "bss_1", "sessions": []
    })
}

/// bot_a's chat, with "two" waiting behind "one".
fn waiting(cx: &mut TestAppContext) -> Fixture {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();
    f.bots.update(cx, |bots, cx| bots.open_chat("bot_a", cx));
    f.gateway
        .answer(SESSIONS, Ok(json!({ "id": "bss_1", "botId": "bot_a" })));
    cx.run_until_parked();
    let cards = [card("brun_2", "queued", "two"), card("brun_1", "running", "one")];
    f.gateway
        .answer(SESSION, Ok(json!({ "session": { "id": "bss_1" }, "runs": cards })));
    cx.run_until_parked();
    f.take_events();
    f
}

fn take_back(f: &Fixture, cx: &mut TestAppContext, edit: bool, answer: nexus_client::Result<Value>) {
    f.bots
        .update(cx, |bots, cx| bots.take_back("bot_a", "brun_2", edit, cx));
    assert!(f.bots.read_with(cx, |bots, _| bots.taking_back("brun_2")));
    f.gateway.answer(CANCEL, answer);
    cx.run_until_parked();
    assert!(!f.bots.read_with(cx, |bots, _| bots.taking_back("brun_2")));
}

fn status(f: &Fixture, cx: &mut TestAppContext) -> Option<BotRunStatus> {
    f.bots.read_with(cx, |bots, _| {
        let chat = bots.chat("bot_a").ready()?;
        chat.cards
            .iter()
            .find(|card| card.run.id == "brun_2")
            .map(|card| card.run.status)
    })
}

fn refused(status: u16) -> nexus_client::Result<Value> {
    Err(CoreError {
        status,
        message: "no".into(),
        code: None,
        interval: None,
        details: None,
    }
    .into())
}

#[gpui_kit::test]
fn a_message_taken_back_leaves_at_once_and_only_edit_brings_its_text(cx: &mut TestAppContext) {
    for (edit, text) in [(true, Some("two".to_string())), (false, None)] {
        let f = waiting(cx);
        take_back(&f, cx, edit, Ok(card("brun_2", "cancelled", "two")));
        assert_eq!(status(&f, cx), Some(BotRunStatus::Cancelled));
        let taken = BotsEvent::TakenBack {
            id: "bot_a".into(),
            text,
        };
        assert!(f.take_events().contains(&taken), "edit: {edit}");
    }
}

#[gpui_kit::test]
fn a_run_that_started_meanwhile_goes_on_and_the_box_says_so(cx: &mut TestAppContext) {
    let f = waiting(cx);
    take_back(&f, cx, true, refused(409));
    assert_eq!(
        status(&f, cx),
        Some(BotRunStatus::Queued),
        "the chat is read again for its state"
    );
    let events = f.take_events();
    assert!(
        !events.iter().any(|event| matches!(event, BotsEvent::TakenBack { .. })),
        "{events:?}"
    );
    f.bots.read_with(cx, |bots, _| {
        assert!(matches!(bots.sending("bot_a"), WriteState::Failed(line) if line.contains("already started")));
        assert!(bots.takes_back(), "another message can still be taken back");
    });
}

#[gpui_kit::test]
fn a_gateway_without_the_route_is_not_asked_again(cx: &mut TestAppContext) {
    let f = waiting(cx);
    take_back(&f, cx, false, refused(404));
    f.bots.read_with(cx, |bots, _| assert!(!bots.takes_back()));
}
