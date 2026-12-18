use super::*;
use crate::bots::BotTrustLevel;
use serde_json::json;

#[test]
fn work_paths_sit_under_their_bot() {
    assert_eq!(start_run("bot_1"), "/v1/bots/bot_1/runs");
    assert_eq!(cancel_run("bot_1", "brun_1"), "/v1/bots/bot_1/runs/brun_1/cancel");
    assert_eq!(workers("bot_1", false), "/v1/bots/bot_1/workers");
    assert_eq!(workers("bot_1", true), "/v1/bots/bot_1/workers?state=all");
    assert_eq!(messages("bot 1"), "/v1/bots/bot%201/messages");
}

#[test]
fn not_served_is_an_unmounted_or_unbuilt_route() {
    for status in [404, 405, 501] {
        assert!(not_served(status), "{status}");
    }
    for status in [400, 401, 403, 409, 429, 500, 502] {
        assert!(!not_served(status), "{status}");
    }
}

#[test]
fn workers_and_messages_read_leniently() {
    let answer = json!({"workers": [
        {"sessionId": "cs_1", "runId": "brun_1", "open": true},
        {"runId": "brun_2", "open": false},
        "nope"
    ]});
    assert_eq!(
        read_workers(&answer),
        [BotWorker {
            session_id: "cs_1".into(),
            run_id: "brun_1".into(),
            open: true
        }]
    );
    let message = read_message(
        &json!({"id": "bmsg_1", "fromBotId": "bot_1", "toKind": "bot", "toId": "bot_2",
        "text": "Flaky, not #4711", "chainId": "ch_1", "hop": 2, "needsOwnerOk": true,
        "createdAt": "2026-12-11T10:00:00Z"}),
    )
    .expect("a message");
    assert_eq!((message.hop, message.needs_owner_ok), (2, true));
    assert_eq!(message.to_kind, MessageTarget::Bot);
    assert_eq!(read_message(&json!({"text": "no id"})), None);
    assert!(read_deleted(&json!({"id": "bot_1", "deleted": true})));
    assert!(!read_deleted(&json!({"id": "bot_1"})));
}

#[test]
fn requests_send_only_what_is_set_and_an_update_can_clear_a_field() {
    assert_eq!(
        serde_json::to_value(StartBotRunRequest::default()).expect("serializes"),
        json!({})
    );
    let message = SendBotMessageRequest {
        text: "Is #4711 flaky?".into(),
        from_bot_id: Some("bot_2".into()),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&message).expect("serializes"),
        json!({"text": "Is #4711 flaky?", "fromBotId": "bot_2"})
    );
    let update = UpdateBotRequest {
        name: Some("CI Doctor".into()),
        model: Some(None),
        trust: Some(BotTrustLevel::Replies),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&update).expect("serializes"),
        json!({"name": "CI Doctor", "model": null, "trust": "replies"})
    );
    let pick = UpdateBotRequest {
        model: Some(Some("gpt-5.5".into())),
        effort: Some(None),
        fast: Some(true),
        agent: Some("codex".into()),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&pick).expect("serializes"),
        json!({"model": "gpt-5.5", "effort": null, "fast": true, "agent": "codex"})
    );
    let worker = StartBotWorkerRequest {
        project: "gateway".into(),
        prompt: "Fix the flaky test".into(),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&worker).expect("serializes"),
        json!({"project": "gateway", "prompt": "Fix the flaky test"})
    );
}
