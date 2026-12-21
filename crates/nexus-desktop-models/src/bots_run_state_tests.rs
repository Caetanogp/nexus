//! Where each run's message stands, and its one line.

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

/// The run alone in its chat, its steps not read.
fn alone(bot: &Bot, card: &RunCard, now_ms: i64) -> Standing {
    stand(bot, card, std::slice::from_ref(card), false, now_ms)
}

fn note(standing: Standing) -> Note {
    match standing.line {
        Line::Note(note) => note,
        line => panic!("no note: {line:?}"),
    }
}

fn paused(reason: Option<BotPauseReason>) -> Bot {
    Bot {
        paused: true,
        paused_reason: reason,
        ..Default::default()
    }
}

#[test]
fn the_next_run_starts_in_the_chat_until_its_start_is_overdue() {
    let (bot, run) = (Bot::default(), card(json!({})));
    // A clock behind Gateway's, or a time that does not read, is no wait.
    for (run, minutes) in [
        (&run, 0),
        (&run, 1),
        (&run, -5),
        (&card(json!({ "queuedAt": "soon" })), 60),
    ] {
        let standing = alone(&bot, run, after(minutes));
        assert_eq!((standing.place, standing.line), (Place::Chat, Line::Starting));
    }
    let slow = note(alone(&bot, &run, after(4)));
    assert_eq!(slow.title, "Not started yet · 4 min");
    assert_eq!(slow.act, Some(Act::TakeBack));
}

#[test]
fn messages_behind_another_wait_on_the_composer_in_turn() {
    let third = card(json!({ "id": "brun_3" }));
    let second = card(json!({ "id": "brun_2" }));
    let place = |run: &RunCard, cards: &[RunCard]| stand(&Bot::default(), run, cards, false, after(60));
    let busy = [third.clone(), second.clone(), card(json!({ "status": "running" }))];
    assert_eq!(place(&third, &busy).place, Place::Queue);
    assert_eq!(place(&second, &busy).place, Place::Queue);
    // The run ended a minute ago: the oldest message moves to the chat, and its start is not late yet.
    let free = [
        third.clone(),
        second.clone(),
        card(json!({ "status": "done", "endedAt": "2026-12-15T10:59:00Z" })),
    ];
    assert_eq!(place(&third, &free).place, Place::Queue);
    assert_eq!(
        place(&second, &free),
        Standing {
            place: Place::Chat,
            line: Line::Starting
        }
    );
}

#[test]
fn a_pause_keeps_messages_on_the_composer_and_says_what_ends_it() {
    let run = card(json!({}));
    for (reason, by_hand) in [
        (Some(BotPauseReason::Owner), true),
        (Some(BotPauseReason::Admin), true),
        (Some(BotPauseReason::KillSwitch), false),
        (None, false),
    ] {
        let bot = paused(reason);
        assert_eq!(alone(&bot, &run, after(60)).place, Place::Queue);
        let line = hold_line(&bot).expect("a line");
        assert_eq!(line.contains("resume"), by_hand, "{line}");
    }
    // A quota pause lets the runs already queued start.
    let quota = paused(Some(BotPauseReason::Quota));
    assert_eq!(alone(&quota, &run, after(0)).line, Line::Starting);
    assert_eq!(hold_line(&quota), None);
}

#[test]
fn a_run_with_no_answer_says_what_happened_and_offers_to_send_again() {
    let bot = Bot::default();
    let failed = json!({ "status": "failed", "startedAt": "2026-12-15T10:00:10Z", "endedAt": "2026-12-15T10:01:30Z" });
    let stopped = note(alone(&bot, &card(failed.clone()), after(9)));
    assert_eq!(stopped.title, "It stopped before it could answer");
    assert_eq!(stopped.detail.as_deref(), Some("After 1 min 20 s."));
    assert_eq!(stopped.act, Some(Act::SendAgain));

    let mut told = failed;
    told["outcomeLine"] = json!("The repository is gone.");
    let told = card(told);
    assert_eq!(
        note(alone(&bot, &told, after(9))).detail.as_deref(),
        Some("The repository is gone.")
    );
    let read = note(stand(&bot, &told, std::slice::from_ref(&told), true, after(9)));
    assert_eq!(
        read.detail.as_deref(),
        Some("After 1 min 20 s."),
        "its steps say the rest"
    );

    let trigger = card(json!({ "status": "failed", "message": null }));
    assert_eq!(
        note(alone(&bot, &trigger, after(9))).act,
        None,
        "there is no message to send"
    );
}

#[test]
fn a_run_gateway_gave_up_on_did_not_start() {
    let title = |fields: Value| note(alone(&Bot::default(), &card(fields), after(999))).title;
    assert_eq!(title(json!({ "status": "expired" })), "It did not start");
    // An older Gateway takes a late run only to end it.
    assert_eq!(
        title(json!({ "status": "failed", "startedAt": "2026-12-15T16:00:01Z" })),
        "It did not start"
    );
    let tried = note(alone(
        &Bot::default(),
        &card(json!({ "status": "expired", "attempt": 3, "reason": { "code": "start_failed" } })),
        after(999),
    ));
    assert_eq!(
        (tried.title.as_str(), tried.detail.as_deref()),
        ("It did not start", Some("The cloud provider failed. It tried 3 times."))
    );
    for status in ["failed", "expired"] {
        let fields = json!({ "status": status, "startedAt": "2026-12-15T16:00:00Z" });
        assert_eq!(title(fields), "It stopped before it could answer");
    }
}

#[test]
fn a_message_taken_back_is_gone_and_a_cancelled_run_is_not() {
    let gone = card(json!({ "status": "cancelled", "endedAt": "2026-12-15T10:01:00Z" }));
    assert_eq!(alone(&Bot::default(), &gone, after(2)).place, Place::Gone);
    let begun = card(json!({ "status": "cancelled", "startedAt": "2026-12-15T10:00:10Z" }));
    assert_eq!(alone(&Bot::default(), &begun, after(2)).place, Place::Chat);
}

#[test]
fn a_run_that_waits_for_the_plan_says_what_it_waits_for_at_once() {
    let bot = Bot::default();
    let used_up = card(json!({ "reason": { "code": "plan_used_up", "untilMs": after(90) } }));
    let line = note(alone(&bot, &used_up, after(0)));
    assert!(
        line.title.starts_with("Your Claude plan is used up until "),
        "{}",
        line.title
    );
    assert_eq!(line.act, Some(Act::SwitchAccount));
    let no_plan = note(alone(&bot, &card(json!({ "reason": { "code": "no_plan" } })), after(0)));
    assert_eq!(
        (no_plan.title.as_str(), no_plan.act),
        ("Connect your Claude plan to start this", Some(Act::Connect))
    );
    let off = note(alone(
        &bot,
        &card(json!({ "reason": { "code": "waiting_for_computer" } })),
        after(30),
    ));
    assert_eq!((off.title.as_str(), off.act), ("Waiting for your computer", None));
    // A reason this app does not know leaves the usual line.
    let other = alone(&bot, &card(json!({ "reason": { "code": "later" } })), after(0));
    assert_eq!(other.line, Line::Starting);
}

#[test]
fn a_run_the_budget_refused_says_so_once_and_offers_the_plan() {
    let refused = card(json!({
        "status": "failed",
        "reason": { "code": "budget_limit", "level": "person", "limitMicros": 1_500_000 },
    }));
    let line = note(alone(&Bot::default(), &refused, after(1)));
    assert_eq!(line.title, "You've reached your monthly limit");
    assert_eq!(line.detail.as_deref(), Some("Your limit is $1.50 a month."));
    assert_eq!(line.act, Some(Act::UsePlan));
    // Another level's limit is not the person's to read.
    let team = card(json!({
        "status": "failed",
        "reason": { "code": "budget_limit", "level": "team", "limitMicros": 9_000_000 },
    }));
    let line = note(alone(&Bot::default(), &team, after(1)));
    assert_eq!(line.detail.as_deref(), Some("A Nexus budget refused this run."));
}
