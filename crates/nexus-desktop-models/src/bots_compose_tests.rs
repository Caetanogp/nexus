use nexus_client::bot_sessions::{RunCard, read_card};
use nexus_client::bots::{Bot, BotPauseReason};
use serde_json::json;

use super::{composing, sent};
use crate::bots::{Chat, WriteState};

fn card(id: &str, status: &str, message: Option<&str>) -> RunCard {
    read_card(&json!({
        "id": id, "botId": "bot_a", "status": status, "queuedAt": "2026-12-12T12:00:00Z", "message": message
    }))
    .expect("a card")
}

fn chat(cards: Vec<RunCard>) -> Chat {
    Chat {
        cards,
        ..Default::default()
    }
}

#[test]
fn a_message_goes_once_the_chat_is_read_and_the_last_one_landed() {
    let bot = Bot::default();
    let idle = chat(vec![]);
    assert!(!composing(&bot, None, &WriteState::Idle).ready);
    assert!(composing(&bot, Some(&idle), &WriteState::Idle).ready);
    assert!(!composing(&bot, Some(&idle), &WriteState::Sending).ready);
    // A failed send can go again.
    assert!(composing(&bot, Some(&idle), &WriteState::Failed("offline".into())).ready);
}

#[test]
fn a_live_run_makes_the_next_message_queue() {
    let bot = Bot::default();
    for (status, queues) in [
        ("queued", true),
        ("running", true),
        ("done", false),
        ("needs_decision", false),
    ] {
        let chat = chat(vec![card("brun_1", status, Some("hi"))]);
        let state = composing(&bot, Some(&chat), &WriteState::Idle);
        assert_eq!((state.ready, state.queues), (true, queues), "{status}");
    }
}

#[test]
fn a_paused_bot_takes_no_message_except_over_its_quota() {
    let chat = chat(vec![]);
    let paused = |reason| Bot {
        paused: true,
        paused_reason: reason,
        ..Default::default()
    };
    let state = |reason| composing(&paused(reason), Some(&chat), &WriteState::Idle);
    let by_hand = state(Some(BotPauseReason::Owner));
    assert!(!by_hand.ready);
    assert!(by_hand.blocked.is_some_and(|line| line.contains("Resume it")));
    // The system lifts the others: the line does not offer a resume that Gateway refuses.
    let switched = state(Some(BotPauseReason::KillSwitch));
    assert!(!switched.ready);
    assert!(switched.blocked.is_some_and(|line| !line.contains("Resume")));
    assert!(state(Some(BotPauseReason::Quota)).ready);
}

#[test]
fn sent_messages_read_oldest_first_and_once() {
    let cards = [
        card("brun_4", "done", Some("again")),
        card("brun_3", "done", None),
        card("brun_2", "done", Some("triage")),
        card("brun_1", "done", Some(" again ")),
    ];
    assert_eq!(sent(&cards), ["triage", "again"]);
}
