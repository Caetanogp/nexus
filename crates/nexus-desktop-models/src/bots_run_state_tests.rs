//! What a run's card says for each state, and how long a wait is normal.

use serde_json::{Value, json};

use super::*;

const QUEUED: &str = "2026-12-15T10:00:00Z";
const MINUTE: i64 = 60_000;

fn card(fields: Value) -> RunCard {
    let mut card = json!({ "id": "brun_1", "botId": "bot_a", "status": "queued", "queuedAt": QUEUED, "message": "hi" });
    for (name, value) in fields.as_object().expect("fields") {
        card[name] = value.clone();
    }
    serde_json::from_value(card).expect("a card")
}

fn after(minutes: i64) -> i64 {
    epoch_ms(QUEUED).expect("a time") + minutes * MINUTE
}

fn alone(bot: &Bot, card: &RunCard, now_ms: i64) -> (&'static str, String) {
    let said = said(bot, card, std::slice::from_ref(card), now_ms);
    (said.word, said.line.unwrap_or_default())
}

fn paused(reason: Option<BotPauseReason>) -> Bot {
    Bot {
        paused: true,
        paused_reason: reason,
        ..Default::default()
    }
}

#[test]
fn a_run_starts_soon_only_while_a_start_is_due() {
    let (bot, run) = (Bot::default(), card(json!({})));
    assert_eq!(alone(&bot, &run, after(0)), ("Queued", "It starts soon.".into()));
    assert_eq!(alone(&bot, &run, after(1)).0, "Queued");
    for (minutes, waited) in [(2, "2 minutes"), (60, "1 hour"), (300, "5 hours"), (2_880, "2 days")] {
        let (word, line) = alone(&bot, &run, after(minutes));
        assert_eq!(word, "Not started");
        assert!(line.contains(&format!("for {waited}.")), "{line}");
    }
    // A clock behind Gateway's, or a time that does not read, is no wait.
    assert_eq!(alone(&bot, &run, after(-5)).0, "Queued");
    assert_eq!(alone(&bot, &card(json!({ "queuedAt": "soon" })), after(60)).0, "Queued");
}

#[test]
fn a_paused_bot_s_run_says_the_pause_holds_it() {
    let run = card(json!({}));
    for reason in [BotPauseReason::Owner, BotPauseReason::Admin] {
        let (word, line) = alone(&paused(Some(reason)), &run, after(60));
        assert_eq!(
            (word, line.as_str()),
            ("On hold", "The bot is paused. Resume it to start this.")
        );
    }
    for reason in [Some(BotPauseReason::KillSwitch), Some(BotPauseReason::OwnerLeft), None] {
        let (word, line) = alone(&paused(reason), &run, after(60));
        assert_eq!(word, "On hold");
        assert!(!line.contains("Resume"), "the person can't lift it: {line}");
    }
    // A quota pause lets the runs already queued start.
    assert_eq!(alone(&paused(Some(BotPauseReason::Quota)), &run, after(0)).0, "Queued");
}

#[test]
fn a_run_behind_another_waits_for_it() {
    let next = card(json!({}));
    let cards = [next.clone(), card(json!({ "id": "brun_0", "status": "running" }))];
    let said = said(&Bot::default(), &next, &cards, after(60));
    assert_eq!(said.word, "Waiting");
    assert_eq!(said.line.as_deref(), Some("It starts when the current run ends."));
}

#[test]
fn a_run_with_no_answer_says_so_and_how_to_retry() {
    let bot = Bot::default();
    for status in ["failed", "expired"] {
        let (_, line) = alone(&bot, &card(json!({ "status": status })), after(1));
        assert!(line.ends_with("Send the message again to retry."), "{line}");
        let (_, line) = alone(&bot, &card(json!({ "status": status, "message": null })), after(1));
        assert!(!line.contains("Send"), "a trigger's run has no message: {line}");
    }
    let late = |started: &str| card(json!({ "status": "failed", "startedAt": started }));
    assert_eq!(alone(&bot, &late("2026-12-15T16:00:00Z"), after(999)).0, "Failed");
    let (word, line) = alone(&bot, &late("2026-12-15T16:00:01Z"), after(999));
    assert_eq!(word, "Not started");
    assert!(line.contains("waited more than 6 hours"), "{line}");
}

#[test]
fn the_outcome_line_wins() {
    let done = card(json!({ "status": "done", "outcomeLine": "opened 2 pull requests" }));
    assert_eq!(
        alone(&Bot::default(), &done, after(1)),
        ("Done", "opened 2 pull requests".into())
    );
    let silent = card(json!({ "status": "done" }));
    assert_eq!(alone(&Bot::default(), &silent, after(1)), ("Done", String::new()));
}
