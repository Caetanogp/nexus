use nexus_client::bot_triggers::{BotTriggerRequest, TriggerKind};

use super::*;

const LIST: &str = "/v1/bots/bot_a/triggers";
const ONE: &str = "/v1/bots/bot_a/triggers/trg_1";

fn trigger(enabled: bool) -> Value {
    json!({
        "id": "trg_1", "botId": "bot_a", "kind": "time", "prompt": "Check CI",
        "schedule": { "cron": "0 9 * * 1-5", "timezone": "Europe/Lisbon" },
        "enabled": enabled, "nextRunAt": "2026-12-16T09:00:00Z"
    })
}

fn listed_triggers(f: &Fixture, cx: &mut TestAppContext) {
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(json!({ "bots": [] })));
    cx.run_until_parked();
    f.bots.update(cx, |bots, cx| bots.load_triggers("bot_a", cx));
    f.gateway.answer(LIST, Ok(json!({ "triggers": [trigger(true)] })));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_switch_puts_the_trigger_back_with_only_enabled_changed(cx: &mut TestAppContext) {
    let f = fixture(cx);
    listed_triggers(&f, cx);
    let read = f.bots.read_with(cx, |bots, _| bots.triggers("bot_a").ready().cloned());
    let read = read.expect("read");
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].next_run_at.as_deref(), Some("2026-12-16T09:00:00Z"));

    f.bots
        .update(cx, |bots, cx| bots.set_trigger_enabled("bot_a", &read[0], false, cx));
    let (verb, path, body) = f.gateway.sent.borrow().last().cloned().expect("sent");
    assert_eq!((verb, path.as_str()), (Verb::Put, ONE));
    let body = body.expect("a body");
    assert_eq!(body["enabled"], json!(false));
    assert_eq!(body["schedule"]["cron"], json!("0 9 * * 1-5"));
    assert_eq!(body["schedule"]["timezone"], json!("Europe/Lisbon"));
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(bots.trigger_write("bot_a"), &WriteState::Sending)
    });

    f.gateway.answer(ONE, Ok(trigger(false)));
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(bots.trigger_write("bot_a"), &WriteState::Idle);
        let list = bots.triggers("bot_a").ready().expect("still read");
        assert!(!list[0].enabled);
    });
    assert!(f.take_events().contains(&BotsEvent::Triggers("bot_a".into())));
}

#[gpui_kit::test]
fn a_new_trigger_joins_the_list_and_a_deleted_one_leaves_it(cx: &mut TestAppContext) {
    let f = fixture(cx);
    listed_triggers(&f, cx);
    let request = BotTriggerRequest {
        kind: TriggerKind::Github,
        prompt: "Review it".into(),
        ..Default::default()
    };
    f.bots
        .update(cx, |bots, cx| bots.save_trigger("bot_a", None, request, cx));
    assert_eq!(f.gateway.sent.borrow().last().map(|(verb, ..)| *verb), Some(Verb::Post));
    f.gateway.answer(
        LIST,
        Ok(json!({ "id": "trg_2", "botId": "bot_a", "kind": "github", "prompt": "Review it", "enabled": true })),
    );
    cx.run_until_parked();
    let ids = |f: &Fixture, cx: &mut TestAppContext| {
        f.bots.read_with(cx, |bots, _| {
            let list = bots.triggers("bot_a").ready().cloned().unwrap_or_default();
            list.into_iter().map(|trigger| trigger.id).collect::<Vec<_>>()
        })
    };
    assert_eq!(ids(&f, cx), ["trg_1", "trg_2"]);

    f.bots.update(cx, |bots, cx| bots.delete_trigger("bot_a", "trg_1", cx));
    assert_eq!(
        f.gateway.sent.borrow().last().map(|(verb, ..)| *verb),
        Some(Verb::Delete)
    );
    f.gateway.answer(ONE, Ok(Value::Null));
    cx.run_until_parked();
    assert_eq!(ids(&f, cx), ["trg_2"]);
}

#[gpui_kit::test]
fn a_failed_write_says_so_and_keeps_the_list(cx: &mut TestAppContext) {
    let f = fixture(cx);
    listed_triggers(&f, cx);
    f.bots.update(cx, |bots, cx| bots.delete_trigger("bot_a", "trg_1", cx));
    f.gateway.answer(ONE, offline());
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert!(matches!(bots.trigger_write("bot_a"), WriteState::Failed(_)));
        assert_eq!(bots.triggers("bot_a").ready().map(Vec::len), Some(1));
    });
}
