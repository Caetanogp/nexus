//! A bot's chat: open, send, follow a live run. Shares `bots_tests.rs`'s fake Gateway.

use gpui_kit::TestAppContext;
use nexus_client::bots::BotRunStatus;
use serde_json::{Value, json};

use super::*;
use crate::bots::chat::{FOLLOW_EVERY, RETRY_EVERY, message};

const SESSIONS: &str = "/v1/bots/bot_a/sessions";
const SESSION: &str = "/v1/bots/bot_a/sessions/bss_1";
const MESSAGES: &str = "/v1/bots/bot_a/sessions/bss_1/messages";

pub(super) fn card(id: &str, status: &str, text: &str) -> Value {
    json!({
        "id": id, "botId": "bot_a", "status": status, "queuedAt": "2026-12-12T12:00:00Z",
        "message": text, "botSessionId": "bss_1", "sessions": []
    })
}

/// Enter `acme` with its list read, then open bot_a's chat with `cards`.
pub(super) fn opened(cx: &mut TestAppContext, cards: Vec<Value>) -> Fixture {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();
    f.bots.update(cx, |bots, cx| bots.open_chat("bot_a", cx));
    f.gateway
        .answer(SESSIONS, Ok(json!({ "id": "bss_1", "botId": "bot_a" })));
    cx.run_until_parked();
    f.gateway
        .answer(SESSION, Ok(json!({ "session": { "id": "bss_1" }, "runs": cards })));
    cx.run_until_parked();
    f.take_events();
    f
}

fn statuses(f: &Fixture, cx: &mut TestAppContext) -> Vec<(String, BotRunStatus)> {
    f.bots.read_with(cx, |bots, _| {
        bots.chat("bot_a")
            .ready()
            .map(|chat| {
                chat.cards
                    .iter()
                    .map(|card| (card.run.id.clone(), card.run.status))
                    .collect()
            })
            .unwrap_or_default()
    })
}

#[test]
fn a_message_is_trimmed_and_checked_before_it_is_sent() {
    assert_eq!(message("  fix the build \n"), Ok("fix the build".into()));
    assert!(message("   ").is_err());
    assert!(message(&"a".repeat(4_000)).is_ok());
    assert!(message(&"a".repeat(4_001)).is_err());
}

#[gpui_kit::test]
fn opening_asks_for_the_one_session_then_reads_its_cards(cx: &mut TestAppContext) {
    let f = opened(cx, vec![card("brun_2", "done", "two"), card("brun_1", "failed", "one")]);
    assert!(
        f.gateway
            .sent
            .borrow()
            .iter()
            .any(|(verb, path, _)| *verb == Verb::Post && path == SESSIONS),
        "the session is asked for with a POST, which answers the one there is"
    );
    assert_eq!(
        statuses(&f, cx),
        [
            ("brun_2".into(), BotRunStatus::Done),
            ("brun_1".into(), BotRunStatus::Failed)
        ]
    );
    f.bots.read_with(cx, |bots, _| {
        assert!(!bots.chat("bot_a").ready().is_some_and(Chat::live))
    });
}

#[gpui_kit::test]
fn a_chat_that_cannot_open_says_so(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();
    f.bots.update(cx, |bots, cx| bots.open_chat("bot_a", cx));
    f.bots
        .read_with(cx, |bots, _| assert_eq!(bots.chat("bot_a"), &Load::Loading));
    f.gateway.answer(SESSIONS, offline());
    cx.run_until_parked();
    f.bots
        .read_with(cx, |bots, _| assert!(matches!(bots.chat("bot_a"), Load::Failed(_))));
    assert!(f.take_events().contains(&BotsEvent::Chat("bot_a".into())));
}

#[gpui_kit::test]
fn an_empty_message_fails_at_once_and_sends_nothing(cx: &mut TestAppContext) {
    let f = opened(cx, vec![]);
    let before = f.gateway.paths().len();
    let sent = f.bots.update(cx, |bots, cx| bots.send("bot_a", "  ", cx));
    assert!(sent.is_err());
    assert_eq!(f.gateway.paths().len(), before);
    f.bots.read_with(cx, |bots, _| {
        assert!(matches!(bots.sending("bot_a"), WriteState::Failed(_)))
    });
}

#[gpui_kit::test]
fn a_message_shows_its_card_and_the_chat_follows_it_until_it_ends(cx: &mut TestAppContext) {
    let f = opened(cx, vec![card("brun_1", "done", "earlier")]);
    f.bots
        .update(cx, |bots, cx| bots.send("bot_a", " triage today's issues ", cx))
        .expect("a message");
    f.bots
        .read_with(cx, |bots, _| assert_eq!(bots.sending("bot_a"), &WriteState::Sending));
    let body = f
        .gateway
        .sent
        .borrow()
        .iter()
        .find(|(_, path, _)| path == MESSAGES)
        .and_then(|(_, _, body)| body.clone());
    assert_eq!(body, Some(json!({ "text": "triage today's issues" })));

    f.gateway
        .answer(MESSAGES, Ok(card("brun_2", "queued", "triage today's issues")));
    cx.run_until_parked();
    assert_eq!(
        statuses(&f, cx),
        [
            ("brun_2".into(), BotRunStatus::Queued),
            ("brun_1".into(), BotRunStatus::Done)
        ]
    );
    f.bots
        .read_with(cx, |bots, _| assert_eq!(bots.sending("bot_a"), &WriteState::Idle));
    // The bot's runs are read again, for the sidebar's dot.
    f.gateway.answer("/v1/bots/bot_a/runs", Ok(json!({ "runs": [] })));

    // A live card: the chat reads the session again after a wait.
    let reads = |f: &Fixture| f.gateway.paths().iter().filter(|path| *path == SESSION).count();
    let before = reads(&f);
    cx.executor().advance_clock(FOLLOW_EVERY);
    cx.run_until_parked();
    assert_eq!(reads(&f), before + 1);
    f.gateway.answer(
        SESSION,
        Ok(json!({ "runs": [card("brun_2", "done", "x"), card("brun_1", "done", "earlier")] })),
    );
    cx.run_until_parked();
    assert_eq!(statuses(&f, cx)[0], ("brun_2".into(), BotRunStatus::Done));

    // Ended: the runs are read once more, and the chat stops reading.
    assert!(f.gateway.paths().ends_with(&["/v1/bots/bot_a/runs".to_string()]));
    let settled = reads(&f);
    cx.executor().advance_clock(FOLLOW_EVERY * 3);
    cx.run_until_parked();
    assert_eq!(reads(&f), settled);
}

#[gpui_kit::test]
fn a_failed_send_says_so_and_keeps_the_cards(cx: &mut TestAppContext) {
    let f = opened(cx, vec![card("brun_1", "done", "earlier")]);
    f.bots
        .update(cx, |bots, cx| bots.send("bot_a", "hi", cx))
        .expect("a message");
    f.gateway.answer(MESSAGES, offline());
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert!(matches!(bots.sending("bot_a"), WriteState::Failed(_)));
        assert_eq!(bots.chat("bot_a").ready().map(|chat| chat.cards.len()), Some(1));
    });
}

/// One read that fails must not end the follow: the card would show its last state for good.
#[gpui_kit::test]
fn a_failed_read_is_tried_again_while_a_card_is_live(cx: &mut TestAppContext) {
    let f = opened(cx, vec![card("brun_1", "queued", "hi")]);
    let reads = |f: &Fixture| f.gateway.paths().iter().filter(|path| *path == SESSION).count();
    cx.executor().advance_clock(FOLLOW_EVERY);
    cx.run_until_parked();
    let before = reads(&f);
    f.gateway.answer(SESSION, offline());
    cx.run_until_parked();
    assert_eq!(statuses(&f, cx), [("brun_1".into(), BotRunStatus::Queued)]);

    // Slower than a read that worked, so a Gateway in trouble gets fewer calls.
    cx.executor().advance_clock(FOLLOW_EVERY);
    cx.run_until_parked();
    assert_eq!(reads(&f), before);
    cx.executor().advance_clock(RETRY_EVERY - FOLLOW_EVERY);
    cx.run_until_parked();
    assert_eq!(reads(&f), before + 1);
    f.gateway
        .answer(SESSION, Ok(json!({ "runs": [card("brun_1", "done", "hi")] })));
    cx.run_until_parked();
    assert_eq!(statuses(&f, cx), [("brun_1".into(), BotRunStatus::Done)]);
}
