//! The History tab's reads: page 1 follows new runs while the tab holds its watch, and Older asks Gateway by cursor,
//! or for its newest hundred once. Shares `bots_tests.rs`'s fake Gateway.

use gpui_kit::TestAppContext;
use nexus_desktop_services::wakeups::UNFOCUSED;
use serde_json::{Value, json};

use super::*;
use crate::bot_runs::Paging;

const HEAD: &str = "/v1/bots/bot_a/runs?limit=20";

/// Runs `from` down to `to`, newest first.
fn runs(from: usize, to: usize) -> Vec<Value> {
    (to..=from)
        .rev()
        .map(|n| json!({ "id": format!("r{n}"), "botId": "bot_a", "status": "done", "queuedAt": "2026-12-12T12:00:00Z" }))
        .collect()
}

fn entered(cx: &mut TestAppContext) -> Fixture {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();
    f
}

fn head_reads(f: &Fixture) -> usize {
    f.gateway.paths().iter().filter(|path| *path == HEAD).count()
}

fn paging(f: &Fixture, cx: &mut TestAppContext) -> (Paging, Option<String>) {
    f.bots.read_with(cx, |bots, _| {
        let history = bots.history("bot_a").expect("History is open");
        (history.paging(), history.range())
    })
}

#[gpui_kit::test]
fn page_one_follows_new_runs_while_the_tab_watches_and_stops_when_it_goes(cx: &mut TestAppContext) {
    let f = entered(cx);
    let watch = f.bots.update(cx, |bots, cx| bots.watch_history("bot_a", cx));
    f.gateway
        .answer(HEAD, Ok(json!({ "runs": runs(40, 21), "nextBefore": "r21" })));
    cx.run_until_parked();
    assert_eq!(paging(&f, cx), (Paging::Cursor, Some("1–20".into())));
    assert!(f.take_events().contains(&BotsEvent::History("bot_a".into())));

    cx.executor().advance_clock(UNFOCUSED);
    cx.run_until_parked();
    assert_eq!(head_reads(&f), 2, "page 1 reads the newest runs again");
    f.gateway
        .answer(HEAD, Ok(json!({ "runs": runs(41, 22), "nextBefore": "r22" })));
    cx.run_until_parked();
    let top = f.bots.read_with(cx, |bots, _| {
        bots.history("bot_a")
            .expect("History")
            .shown()
            .first()
            .map(|card| card.run.id.clone())
    });
    assert_eq!(top.as_deref(), Some("r41"));

    drop(watch);
    cx.executor().advance_clock(UNFOCUSED * 2);
    cx.run_until_parked();
    assert_eq!(head_reads(&f), 2, "nothing reads once the tab is gone");
}

#[gpui_kit::test]
fn older_asks_by_cursor_and_an_older_gateway_is_read_once_in_full(cx: &mut TestAppContext) {
    let f = entered(cx);
    let _watch = f.bots.update(cx, |bots, cx| bots.watch_history("bot_a", cx));
    f.gateway
        .answer(HEAD, Ok(json!({ "runs": runs(40, 21), "nextBefore": "r21" })));
    cx.run_until_parked();
    f.bots.update(cx, |bots, cx| bots.history_older("bot_a", cx));
    f.gateway.answer(
        "/v1/bots/bot_a/runs?limit=20&before=r21",
        Ok(json!({ "runs": runs(20, 1), "nextBefore": null })),
    );
    cx.run_until_parked();
    assert_eq!(paging(&f, cx), (Paging::Cursor, Some("21–40".into())));
    // Off page 1, nothing follows.
    cx.executor().advance_clock(UNFOCUSED * 2);
    cx.run_until_parked();
    assert_eq!(head_reads(&f), 1);

    let f = entered(cx);
    let _watch = f.bots.update(cx, |bots, cx| bots.watch_history("bot_a", cx));
    f.gateway.answer(HEAD, Ok(json!({ "runs": runs(40, 21) })));
    cx.run_until_parked();
    f.bots.update(cx, |bots, cx| bots.history_older("bot_a", cx));
    f.gateway
        .answer("/v1/bots/bot_a/runs?limit=100", Ok(json!({ "runs": runs(40, 1) })));
    cx.run_until_parked();
    assert_eq!(paging(&f, cx), (Paging::Local, Some("21–40".into())));
}

#[gpui_kit::test]
fn a_failed_older_read_leaves_page_one_following(cx: &mut TestAppContext) {
    let f = entered(cx);
    let _watch = f.bots.update(cx, |bots, cx| bots.watch_history("bot_a", cx));
    f.gateway
        .answer(HEAD, Ok(json!({ "runs": runs(40, 21), "nextBefore": "r21" })));
    cx.run_until_parked();
    f.bots.update(cx, |bots, cx| bots.history_older("bot_a", cx));
    f.gateway.answer("/v1/bots/bot_a/runs?limit=20&before=r21", offline());
    cx.run_until_parked();
    assert_eq!(paging(&f, cx), (Paging::Cursor, Some("1–20".into())));
    cx.executor().advance_clock(UNFOCUSED);
    cx.run_until_parked();
    assert_eq!(head_reads(&f), 2, "page 1 still reads the newest runs");
}

#[gpui_kit::test]
fn a_failed_first_read_says_so_and_try_again_reads_again(cx: &mut TestAppContext) {
    let f = entered(cx);
    let _watch = f.bots.update(cx, |bots, cx| bots.watch_history("bot_a", cx));
    f.gateway.answer(HEAD, offline());
    cx.run_until_parked();
    let failed = f.bots.read_with(cx, |bots, _| {
        matches!(
            bots.history("bot_a").map(|history| history.reading()),
            Some(crate::bot_runs::Reading::Failed(_))
        )
    });
    assert!(failed);
    f.bots.update(cx, |bots, cx| bots.read_history_head("bot_a", cx));
    f.gateway.answer(HEAD, Ok(json!({ "runs": [], "nextBefore": null })));
    cx.run_until_parked();
    assert_eq!(paging(&f, cx), (Paging::Cursor, None));
}
