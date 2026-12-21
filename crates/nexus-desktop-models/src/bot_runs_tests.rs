use chrono::{FixedOffset, TimeZone as _};
use nexus_client::bot_sessions::read_card;
use serde_json::{Value, json};

use super::*;

fn card(fields: Value) -> RunCard {
    let mut card = json!({ "id": "r", "botId": "bot_1", "status": "done", "queuedAt": "2026-12-18T09:00:00Z" });
    card.as_object_mut()
        .expect("an object")
        .extend(fields.as_object().expect("an object").clone());
    read_card(&card).expect("a card")
}

/// Runs `from` down to `to` (newest first), ids "r{n}".
fn runs(from: usize, to: usize) -> Vec<RunCard> {
    (to..=from)
        .rev()
        .map(|n| card(json!({ "id": format!("r{n}") })))
        .collect()
}

fn page(runs: Vec<RunCard>, cursor: Option<Option<&str>>) -> BotRunPage {
    BotRunPage {
        runs,
        next_before: cursor.flatten().map(String::from),
        cursor: cursor.is_some(),
    }
}

fn ids(history: &History) -> (String, String) {
    let shown = history.shown();
    (
        shown.first().map(|card| card.run.id.clone()).unwrap_or_default(),
        shown.last().map(|card| card.run.id.clone()).unwrap_or_default(),
    )
}

#[test]
fn a_gateway_with_a_cursor_pages_twenty_at_a_time_and_newer_goes_back_through_held_pages() {
    let mut history = History::default();
    history.start();
    assert_eq!(*history.reading(), Reading::Loading);
    history.take_head(page(runs(100, 81), Some(Some("r81"))));
    assert_eq!(history.paging(), Paging::Cursor);
    assert_eq!((history.can_newer(), history.can_older()), (false, true));
    assert_eq!(history.range().as_deref(), Some("1–20"));

    let ask = history.older().expect("a read");
    assert_eq!(
        ask,
        Ask {
            limit: 20,
            before: Some("r81".into())
        }
    );
    assert_eq!(history.older(), None, "one read at a time");
    history.take_older(page(runs(80, 61), Some(Some("r61"))));
    assert_eq!(ids(&history), ("r80".into(), "r61".into()));
    assert_eq!(history.range().as_deref(), Some("21–40"));
    assert!(!history.live());

    assert!(history.newer());
    assert_eq!(ids(&history), ("r100".into(), "r81".into()));
    assert_eq!(history.older(), None, "the page after is held");
    assert_eq!(history.page(), 1);

    let ask = history.older().expect("a read");
    history.take_older(page(runs(60, 55), Some(None)));
    assert_eq!(ask.before.as_deref(), Some("r61"));
    assert_eq!(history.range().as_deref(), Some("41–46"));
    assert!(!history.can_older());
    assert!(!history.capped(), "a cursor shows every run");
}

#[test]
fn an_older_gateway_reads_its_hundred_once_and_its_last_page_says_older_runs_do_not_show() {
    let mut history = History::default();
    history.take_head(page(runs(150, 131), None));
    assert_eq!(history.paging(), Paging::Local);
    assert!(history.can_older());

    let ask = history.older().expect("a read");
    assert_eq!(
        ask,
        Ask {
            limit: 100,
            before: None
        }
    );
    history.take_older(page(runs(150, 51), None));
    assert_eq!(ids(&history), ("r130".into(), "r111".into()));
    for _ in 0..3 {
        assert_eq!(history.older(), None, "paged here");
    }
    assert_eq!(history.range().as_deref(), Some("81–100"));
    assert!(!history.can_older());
    assert!(history.capped());
    assert!(history.newer());
    assert!(!history.capped(), "only on the last page");
}

#[test]
fn an_older_gateway_with_fewer_runs_than_it_sends_shows_them_all_without_the_note() {
    let mut history = History::default();
    history.take_head(page(runs(30, 11), None));
    history.older().expect("a read");
    history.take_older(page(runs(30, 1), None));
    assert_eq!(history.range().as_deref(), Some("21–30"));
    assert!(!history.can_older());
    assert!(!history.capped());

    let mut short = History::default();
    short.take_head(page(runs(5, 1), None));
    assert!(!short.can_older(), "a short first page is all there is");
}

#[test]
fn a_refresh_puts_new_runs_on_top_and_keeps_the_older_ones() {
    let mut history = History::default();
    history.take_head(page(runs(100, 81), Some(Some("r81"))));
    let mut head = runs(102, 101);
    head.extend(runs(100, 83));
    history.take_head(page(head, Some(Some("r83"))));
    assert_eq!(ids(&history), ("r102".into(), "r83".into()));
    // r82 and r81 are held; the cursor still follows r81 for the rest of page 2.
    assert_eq!(history.older().and_then(|ask| ask.before).as_deref(), Some("r81"));
    history.take_older(page(runs(80, 61), Some(Some("r61"))));
    assert_eq!(ids(&history), ("r82".into(), "r63".into()));

    // More new runs than a page: the held ones no longer follow on, and the list starts again.
    let mut history = History::default();
    history.take_head(page(runs(100, 81), Some(Some("r81"))));
    history.take_head(page(runs(140, 121), Some(Some("r121"))));
    assert_eq!(ids(&history), ("r140".into(), "r121".into()));
    assert_eq!(history.older().and_then(|ask| ask.before).as_deref(), Some("r121"));
}

#[test]
fn a_failed_first_read_shows_and_a_failed_refresh_does_not() {
    let mut history = History::default();
    history.start();
    history.fail("Gateway is away".into(), false);
    assert_eq!(*history.reading(), Reading::Failed("Gateway is away".into()));
    history.start();
    history.take_head(page(runs(3, 1), Some(None)));
    assert_eq!(*history.reading(), Reading::Idle);
    history.fail("Gateway is away".into(), true);
    assert_eq!(*history.reading(), Reading::Idle);
}

#[test]
fn only_runs_that_came_in_after_a_draw_arrive() {
    let shown = runs(3, 1);
    assert!(arrivals(&[], &shown).is_empty());
    assert_eq!(arrivals(&["r2".into(), "r1".into()], &shown), ["r3"]);
}

#[test]
fn when_says_today_yesterday_or_the_date() {
    let zone = FixedOffset::east_opt(3600).expect("a zone");
    let now = zone.with_ymd_and_hms(2026, 12, 18, 15, 0, 0).single().expect("a time");
    assert_eq!(when("2026-12-18T08:00:00Z", &now), "Today, 09:00");
    assert_eq!(when("2026-12-17T17:21:00Z", &now), "Yesterday, 18:21");
    assert_eq!(when("2026-12-16T16:12:00Z", &now), "Wed 16 Dec, 17:12");
    assert_eq!(when("2025-12-16T16:12:00Z", &now), "Tue 16 Dec 2025, 17:12");
    assert_eq!(when("not a time", &now), "");
}

#[test]
fn woke_by_names_the_trigger_the_message_or_run_now() {
    let schedule = card(json!({ "source": "time", "triggerId": "t1" }));
    let woke = woke_by(&schedule, Some("Every weekday at 09:00"));
    assert_eq!(
        (woke.icon, woke.short.as_str()),
        (WokeIcon::Schedule, "Every weekday at 09:00")
    );
    assert_eq!(woke_by(&schedule, None).short, "Schedule");

    let github = card(json!({ "source": "github", "message": "PR opened · nexus #2051" }));
    assert_eq!(
        woke_by(&github, Some("Pull request opened")).full,
        "GitHub · PR opened · nexus #2051"
    );
    let chat = card(json!({ "source": "mention", "message": " Close the stale ones " }));
    assert_eq!(woke_by(&chat, None).short, "“Close the stale ones”");
    let bot = card(json!({ "source": "bot", "message": "Post it" }));
    assert_eq!(woke_by(&bot, None).full, "Message from another bot · “Post it”");
    assert_eq!(woke_by(&card(json!({ "source": "manual" })), None).short, "Run now");
    // Gateway starts a chat message's run as a manual one: the message says what woke it.
    let sent = card(json!({ "source": "manual", "botSessionId": "bss_1", "message": "Hi" }));
    assert_eq!(
        (woke_by(&sent, None).icon, woke_by(&sent, None).short.as_str()),
        (WokeIcon::Chat, "“Hi”")
    );
    let unread = card(json!({ "source": "manual", "botSessionId": "bss_1" }));
    assert_eq!(woke_by(&unread, None).short, "A message");

    // A Gateway that sends no source: the trigger, a message, else by hand.
    let triggered = card(json!({ "triggerId": "t1" }));
    assert_eq!(woke_by(&triggered, Some("A Slack message")).short, "A Slack message");
    assert_eq!(woke_by(&card(json!({ "message": "hi" })), None).icon, WokeIcon::Chat);
    assert_eq!(woke_by(&card(json!({})), None).icon, WokeIcon::RunNow);
}

#[test]
fn an_expired_row_says_why_it_did_not_start_not_only_that_it_waited() {
    let text = |fields: Value| outcome(&card(fields)).text;
    let reason = json!({ "code": "start_failed", "errorCode": "cloud_capacity" });
    assert_eq!(
        text(json!({ "status": "expired", "attempt": 3, "reason": reason })),
        "It did not start. No cloud machine was free. It tried 3 times."
    );
    assert_eq!(
        text(json!({ "status": "expired", "attempt": 3 })),
        "It did not start. It tried 3 times."
    );
    assert_eq!(
        text(json!({ "status": "expired" })),
        "It did not start. It waited more than 6 hours."
    );
    let refused = outcome(&card(
        json!({ "status": "failed", "attempt": 1, "reason": { "code": "cloud_unavailable" } }),
    ));
    assert_eq!(
        (refused.text.as_str(), refused.tone),
        (
            "It couldn't start. Cloud machines aren't available right now.",
            Tone::Error
        )
    );
    let lapsed = json!({ "status": "expired", "attempt": 1, "startedAt": "2026-12-18T09:00:05Z" });
    assert_eq!(text(lapsed), "It stopped before it finished");
}

#[test]
fn the_outcome_is_the_line_or_why_it_failed_or_waits() {
    let done = outcome(&card(json!({ "outcomeLine": "Triaged 14 PRs" })));
    assert_eq!(
        (done.text.as_str(), done.tone, done.why),
        ("Triaged 14 PRs", Tone::Plain, false)
    );
    let failed = outcome(&card(
        json!({ "status": "failed", "outcomeLine": "The machine stopped answering" }),
    ));
    assert_eq!(
        (failed.text.as_str(), failed.tone),
        ("The machine stopped answering", Tone::Error)
    );
    let refused = outcome(&card(
        json!({ "status": "failed", "reason": { "code": "budget_limit" } }),
    ));
    assert_eq!(refused.text, "You've reached your monthly limit");
    let waiting = outcome(&card(
        json!({ "status": "queued", "reason": { "code": "waiting_for_computer" } }),
    ));
    assert_eq!(
        (waiting.text.as_str(), waiting.why),
        ("Waiting for your computer", true)
    );
    let running = outcome(&card(json!({ "status": "running", "outcomeLine": "half way" })));
    assert_eq!((running.text.as_str(), running.tone), ("Working…", Tone::Faint));
    assert_eq!(outcome(&card(json!({ "status": "needs_decision" }))).tone, Tone::Strong);
}

#[test]
fn took_runs_from_start_to_end_and_counts_on_while_running() {
    let started = json!({ "startedAt": "2026-12-18T09:00:00Z" });
    let mut ended = started.clone();
    ended["endedAt"] = json!("2026-12-18T09:00:40Z");
    assert_eq!(took(&card(ended), 0), "40 s");
    let mut running = started.clone();
    running["status"] = json!("running");
    let now = epoch_ms("2026-12-18T10:05:00Z").expect("a time");
    assert_eq!(took(&card(running), now), "1 h 5 min");
    assert_eq!(took(&card(started), now), "—", "an ended run with no end time");
    assert_eq!(took(&card(json!({ "status": "queued" })), now), "—");
}

#[test]
fn cost_shows_cents_and_nothing_as_a_dash() {
    assert_eq!(cost(0), "—");
    assert_eq!(cost(4_000), "<$0.01");
    assert_eq!(cost(90_000), "$0.09");
}

#[test]
fn sessions_are_named_by_role_and_attempt() {
    let run = card(json!({ "sessions": [
        { "id": "a", "role": "run", "attempt": 1 }, { "id": "b", "role": "run", "attempt": 2 },
        { "id": "c", "role": "worker" }, { "id": "d", "role": "worker" }
    ]}));
    let labels: Vec<String> = (0..4).map(|at| session_label(&run.sessions, at)).collect();
    assert_eq!(labels, ["Run", "Run · attempt 2", "Worker 1", "Worker 2"]);
}
