//! The Overview's When it runs: a row opens the trigger form in place, and its Save writes the whole row at once.

use std::rc::Rc;

use gpui_kit::{TestAppContext, VisualTestContext};
use nexus_desktop_services::gateway_call::Verb;
use serde_json::{Value, json};

use super::super::Tab;
use super::super::fixture::{Gateway, bot, draw, open_on};

const TRIGGERS: &str = "/v1/bots/bot_a/triggers";

fn trigger(id: &str, kind: &str, filter: Value) -> Value {
    json!({ "id": id, "botId": "bot_a", "kind": kind, "prompt": "Look", "filter": filter, "enabled": true })
}

/// The Overview of a bot whose triggers are `triggers`.
fn overview(cx: &mut TestAppContext, triggers: Vec<Value>) -> (Rc<Gateway>, &mut VisualTestContext) {
    let gateway = Rc::new(Gateway::default());
    for saved in &triggers {
        gateway.set(
            &format!("{TRIGGERS}/{}", saved["id"].as_str().unwrap_or_default()),
            saved.clone(),
        );
    }
    gateway.set(TRIGGERS, json!({ "triggers": triggers }));
    let (page, gateway, cx) = open_on(cx, gateway, bot(None), Vec::new());
    cx.update(|_, cx| cx.set_reduce_motion(true));
    page.update(cx, |page, cx| page.set_tab(Tab::Overview, cx));
    draw(cx);
    (gateway, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let Some(bounds) = cx.debug_bounds(selector) else {
        panic!("{selector} is not drawn");
    };
    cx.simulate_click(bounds.center(), Default::default());
    draw(cx);
}

#[gpui_kit::test]
fn a_github_row_opens_filled_and_saves_every_repository_in_one_batch(cx: &mut TestAppContext) {
    let (gateway, cx) = overview(
        cx,
        vec![
            trigger("trg_1", "github", json!({ "kind": "push", "repo": "acme/web" })),
            trigger("trg_2", "github", json!({ "kind": "push", "repo": "acme/api" })),
        ],
    );
    click(cx, "bot-trigger-0");
    assert!(cx.debug_bounds("bot-sheet").is_some(), "the form opens in the row");
    assert!(
        cx.debug_bounds("bot-add-trigger").is_none(),
        "Add hides while it is open"
    );
    click(cx, "bot-sheet-add");
    let puts: Vec<(String, Value)> = gateway
        .sent
        .borrow()
        .iter()
        .filter(|(verb, _, _)| *verb == Verb::Put)
        .map(|(_, path, body)| (path.clone(), body.clone().unwrap_or_default()["filter"].clone()))
        .collect();
    assert_eq!(
        puts,
        vec![
            (
                format!("{TRIGGERS}/trg_1"),
                json!({ "kind": "push", "repo": "acme/web" })
            ),
            (
                format!("{TRIGGERS}/trg_2"),
                json!({ "kind": "push", "repo": "acme/api" })
            ),
        ]
    );
    assert!(cx.debug_bounds("bot-sheet").is_none(), "the form closes once saved");
}

#[gpui_kit::test]
fn a_slack_row_saved_with_a_name_opens_and_saves_the_picked_channel_id(cx: &mut TestAppContext) {
    let gateway = Rc::new(Gateway::default());
    gateway.set(
        nexus_client::connector_reads::SLACK_CHANNELS_READ,
        json!({ "channels": [
            { "id": "D1", "name": "dm", "is_im": true },
            { "id": "C1", "name": "eng-alerts" },
        ], "next": null }),
    );
    let saved = trigger("trg_1", "slack", json!({ "channel": "eng-alerts" }));
    gateway.set(&format!("{TRIGGERS}/trg_1"), saved.clone());
    gateway.set(TRIGGERS, json!({ "triggers": [saved] }));
    let (page, gateway, cx) = open_on(cx, gateway, bot(None), Vec::new());
    cx.update(|_, cx| cx.set_reduce_motion(true));
    page.update(cx, |page, cx| page.set_tab(Tab::Overview, cx));
    draw(cx);

    click(cx, "bot-trigger-0");
    assert!(
        cx.debug_bounds("bot-sheet").is_some(),
        "the row opens to pick the channel again"
    );
    click(cx, "bot-sheet-add");
    assert!(
        !gateway.sent.borrow().iter().any(|(verb, _, _)| *verb == Verb::Put),
        "no channel is picked yet"
    );
    click(cx, "bot-channel");
    assert!(
        cx.debug_bounds("bot-channel-1").is_none(),
        "a direct message is no channel"
    );
    click(cx, "bot-channel-0");
    click(cx, "bot-on-Only @-mentions of it");
    click(cx, "bot-sheet-add");
    let put = gateway
        .sent
        .borrow()
        .iter()
        .find(|(verb, _, _)| *verb == Verb::Put)
        .map(|(_, path, body)| (path.clone(), body.clone().unwrap_or_default()["filter"].clone()));
    assert_eq!(
        put,
        Some((
            format!("{TRIGGERS}/trg_1"),
            json!({ "channel": "C1", "kind": "mention" })
        ))
    );
}

#[gpui_kit::test]
fn a_webhook_row_says_it_never_runs_and_does_not_open(cx: &mut TestAppContext) {
    let (_, cx) = overview(cx, vec![trigger("trg_1", "webhook", Value::Null)]);
    click(cx, "bot-trigger-0");
    assert!(cx.debug_bounds("bot-sheet").is_none());
}
