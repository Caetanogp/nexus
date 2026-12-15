use super::*;
use serde_json::json;

#[test]
fn trigger_paths_sit_under_their_bot() {
    assert_eq!(triggers("bot_1"), "/v1/bots/bot_1/triggers");
    assert_eq!(trigger("bot_1", "btr_1"), "/v1/bots/bot_1/triggers/btr_1");
    assert_eq!(trigger("bot_1", "a/b"), "/v1/bots/bot_1/triggers/a%2Fb");
}

#[test]
fn a_trigger_list_reads_leniently() {
    let answer = json!({"triggers": [
        {"id": "btr_1", "botId": "bot_1", "kind": "time", "prompt": "Sum up yesterday",
         "schedule": {"cron": "0 9 * * 1-5", "timezone": "Europe/Lisbon"}, "allowedSenders": [], "enabled": true},
        {"id": "btr_2", "botId": "bot_1", "kind": "github", "prompt": "Fix the red check",
         "filter": {"event": "check_run", "conclusion": "failure", "branch": "main"},
         "allowedSenders": ["u1", 7], "enabled": false},
        {"id": "btr_3", "botId": "bot_1", "kind": "carrier_pigeon", "prompt": "?", "allowedSenders": [], "enabled": true},
        {"botId": "bot_1", "kind": "manual", "prompt": "no id"},
        "not an object"
    ]});
    let read = read_triggers(&answer);
    assert_eq!(read.len(), 3);
    assert_eq!(read[0].kind, TriggerKind::Time);
    assert_eq!(
        read[0].schedule.as_ref().and_then(|s| s.cron.as_deref()),
        Some("0 9 * * 1-5")
    );
    assert_eq!(read[1].kind, TriggerKind::Github);
    assert_eq!(read[1].allowed_senders, ["u1"]);
    assert!(!read[1].enabled);
    assert_eq!(read[2].kind, TriggerKind::Unknown);
    assert_eq!(read_triggers(&json!("nope")), Vec::new());
}

#[test]
fn a_trigger_request_sends_only_what_is_set_and_round_trips_a_switch() {
    let request = BotTriggerRequest {
        kind: TriggerKind::Time,
        prompt: "Sum up yesterday".into(),
        schedule: Some(TriggerSchedule {
            cron: Some("0 9 * * 1-5".into()),
            timezone: "Europe/Lisbon".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&request).expect("serializes"),
        json!({"kind": "time", "prompt": "Sum up yesterday",
               "schedule": {"cron": "0 9 * * 1-5", "timezone": "Europe/Lisbon"}})
    );
    let saved = read_trigger(
        &json!({"id": "btr_1", "botId": "bot_1", "kind": "slack", "prompt": "Answer",
        "filter": {"channel": "C1"}, "allowedSenders": [], "enabled": true}),
    )
    .expect("a trigger");
    let mut off = saved.request();
    off.enabled = Some(false);
    assert_eq!(
        serde_json::to_value(&off).expect("serializes"),
        json!({"kind": "slack", "prompt": "Answer", "filter": {"channel": "C1"}, "enabled": false})
    );
    assert_eq!(read_trigger(&json!({"kind": "slack"})), None);
}

/// A `PUT` replaces the whole trigger: a switch sent back keeps its overlap, catch-up and notify settings, and a value
/// this client does not know goes back unset rather than as a word Gateway would refuse.
#[test]
fn a_switch_keeps_every_setting_of_its_trigger() {
    let saved = read_trigger(
        &json!({"id": "btr_1", "botId": "bot_1", "kind": "time", "prompt": "Sum up",
        "schedule": {"cron": "0 9 * * 1-5", "timezone": "UTC"}, "notify": "on_change", "reportTo": "slack",
        "maxRunsPerDay": 3, "overlap": "queue_one", "catchUp": "none", "allowedSenders": [], "enabled": true,
        "nextRunAt": "2026-12-16T09:00:00Z"}),
    )
    .expect("a trigger");
    assert_eq!(saved.next_run_at.as_deref(), Some("2026-12-16T09:00:00Z"));
    let mut off = saved.request();
    off.enabled = Some(false);
    assert_eq!(
        serde_json::to_value(&off).expect("serializes"),
        json!({"kind": "time", "prompt": "Sum up", "schedule": {"cron": "0 9 * * 1-5", "timezone": "UTC"},
               "notify": "on_change", "reportTo": "slack", "maxRunsPerDay": 3, "overlap": "queue_one",
               "catchUp": "none", "enabled": false})
    );
    let odd = read_trigger(
        &json!({"id": "btr_2", "kind": "time", "prompt": "Sum up", "notify": "hourly",
        "overlap": "merge", "catchUp": "some", "reportTo": "email", "enabled": true}),
    )
    .expect("a trigger");
    assert_eq!(odd.catch_up, Some(TriggerCatchUp::Unknown));
    assert_eq!(
        serde_json::to_value(odd.request()).expect("serializes"),
        json!({"kind": "time", "prompt": "Sum up", "enabled": true})
    );
}
