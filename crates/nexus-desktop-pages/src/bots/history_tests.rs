//! History: a row opens its details in place, a page change closes them, and a bot that never ran says so.

use std::rc::Rc;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::super::fixture::{Gateway, bot, draw, open_on};
use super::super::{BotPage, Tab};

const HEAD: &str = "/v1/bots/bot_a/runs?limit=20";

/// Runs `from` down to `to`, newest first; the newest has a session to open.
fn runs(from: usize, to: usize) -> Vec<Value> {
    (to..=from)
        .rev()
        .map(|n| {
            json!({
                "id": format!("r{n}"), "botId": "bot_a", "status": "done", "queuedAt": "2026-12-12T12:00:00Z",
                "source": "manual", "outcomeLine": format!("Run {n}"),
                "sessions": [{ "id": format!("cs_{n}"), "role": "run", "attempt": 1 }]
            })
        })
        .collect()
}

fn history(cx: &mut TestAppContext, gateway: Rc<Gateway>) -> (Entity<BotPage>, &mut VisualTestContext) {
    let (page, _, cx) = open_on(cx, gateway, bot(None), Vec::new());
    cx.update(|_, cx| cx.set_reduce_motion(true));
    page.update(cx, |page, cx| page.set_tab(Tab::History, cx));
    draw(cx);
    (page, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let Some(bounds) = cx.debug_bounds(selector) else {
        panic!("{selector} is not drawn");
    };
    cx.simulate_click(bounds.center(), Default::default());
    draw(cx);
}

fn open_rows(page: &Entity<BotPage>, cx: &mut VisualTestContext) -> usize {
    page.read_with(cx, |page, cx| {
        page.history.as_ref().map_or(0, |history| history.read(cx).open.len())
    })
}

#[gpui_kit::test]
fn a_row_opens_its_details_in_place_and_a_page_change_closes_them(cx: &mut TestAppContext) {
    let gateway = Rc::new(Gateway::default());
    // A Gateway without cursors: page 1, then its newest hundred once.
    gateway.set(HEAD, json!({ "runs": runs(25, 6) }));
    gateway.set("/v1/bots/bot_a/runs?limit=100", json!({ "runs": runs(25, 1) }));
    let (page, cx) = history(cx, gateway.clone());
    // Tall enough that the pager under twenty rows and an open row is in the window.
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1400.), gpui_kit::px(1600.)));
    draw(cx);
    assert!(cx.debug_bounds("bot-history-pager").is_some());
    assert!(cx.debug_bounds("bot-history-details").is_none());

    click(cx, "bot-history-row");
    assert_eq!(open_rows(&page, cx), 1);
    assert!(
        cx.debug_bounds("bot-history-details").is_some(),
        "the details open under the row"
    );

    click(cx, "bot-history-older");
    assert!(gateway.paths().contains(&"/v1/bots/bot_a/runs?limit=100".to_string()));
    assert_eq!(open_rows(&page, cx), 0, "a page change closes the details");
    assert!(cx.debug_bounds("bot-history-details").is_none());

    // Leaving the tab drops its watch: page 1 stops following.
    page.update(cx, |page, cx| page.set_tab(Tab::Chat, cx));
    assert!(page.read_with(cx, |page, _| page.history.is_none()));
}

#[gpui_kit::test]
fn a_bot_that_never_ran_says_how_it_wakes(cx: &mut TestAppContext) {
    let gateway = Rc::new(Gateway::default());
    gateway.set(HEAD, json!({ "runs": [], "nextBefore": null }));
    let (_, cx) = history(cx, gateway);
    assert!(cx.debug_bounds("bot-history-empty").is_some());
    assert!(cx.debug_bounds("bot-history-pager").is_none());
}

#[gpui_kit::test]
fn a_failed_read_offers_try_again(cx: &mut TestAppContext) {
    let gateway = Rc::new(Gateway::default());
    let (_, cx) = history(cx, gateway.clone());
    assert!(cx.debug_bounds("bot-history-failed").is_some());
    gateway.set(HEAD, json!({ "runs": runs(3, 1), "nextBefore": null }));
    click(cx, "bot-history-retry");
    assert!(cx.debug_bounds("bot-history-pager").is_some());
}
