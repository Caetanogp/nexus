use super::*;
use PermissionMode::{Auto, Default, Plan};

mod app_http;
mod mcp;
mod session_failure;

fn start_session(spec: Start) -> (Driver, Value) {
    start_with_mcp(spec, SessionMcp::default())
}

fn open_with_mcp(mode: PermissionMode, resume: bool, mcp: SessionMcp) -> (Driver, Value) {
    start_with_mcp(
        Start {
            mode,
            resume,
            ..start()
        },
        mcp,
    )
}

fn start_with_mcp(spec: Start, mcp: SessionMcp) -> (Driver, Value) {
    let mut driver = Driver::new(&spec, crate::harness::grok::ACP_PROFILE);
    driver.session_mcp(mcp);
    let id = sent(&driver.open())[0]["id"].clone();
    let out = driver.read(
        &json!({
            "jsonrpc":"2.0", "id":id,
            "result":{
                "protocolVersion":1,
                "authMethods":[{"id":"grok.com"}],
                "agentCapabilities":{"loadSession":true,"mcpCapabilities":{"http":true,"sse":true}}
            }
        })
        .to_string(),
    );
    let [request]: [Value; 1] = sent(&out).try_into().expect("one session request");
    assert_eq!(
        request["method"],
        if spec.resume { "session/load" } else { "session/new" }
    );
    (driver, request)
}

fn open(mode: PermissionMode, resume: bool) -> (Driver, Value) {
    start_session(Start {
        mode,
        resume,
        ..start()
    })
}

fn answer_open(driver: &mut Driver, id: &Value, mode: PermissionMode) -> Value {
    let out = driver.read(&json!({"jsonrpc":"2.0","id":id,"result":{"sessionId":SESSION}}).to_string());
    let [request]: [Value; 1] = sent(&out).try_into().expect("one set_mode request");
    assert_eq!(request["method"], "session/set_mode");
    assert_eq!(request["params"]["modeId"], if mode == Plan { "plan" } else { "ask" });
    request["id"].clone()
}

#[test]
fn auto_sets_the_opening_flag_and_only_new_sessions_get_tool_rules() {
    for resume in [false, true] {
        for mode in [Default, Plan, Auto] {
            let (_, request) = open(mode, resume);
            let meta = &request["params"]["_meta"];
            assert_eq!(meta["autoMode"], mode == Auto);
            assert_eq!(meta["yoloMode"], false);
            assert_eq!(meta.get("rules").is_some(), !resume);
        }
    }
}

#[test]
fn auto_holds_the_first_prompt_until_ask_is_confirmed_and_notices_only_on_create() {
    let notice = "Grok's Auto-review decides which commands run without asking. If Auto-review is off, Grok asks first. \
                  To enable it, set `enabled = true` under `[auto_mode]` in `~/.grok/config.toml`.";
    for resume in [false, true] {
        let (mut driver, open) = open(Auto, resume);
        assert!(sent(&driver.prompt("hello".into(), vec![])).is_empty());
        let id = answer_open(&mut driver, &open["id"], Auto);
        let out = driver.read(&reply(&id, None));
        assert_eq!(methods(&out), ["session/prompt"]);
        assert_eq!(driver.in_force.1, Auto);
        assert_eq!(notices(&out), if resume { vec![] } else { vec![notice.to_owned()] });

        let out = driver.say(Say::Mode {
            request: "same".into(),
            mode: Auto,
        });
        assert_eq!(methods(&out), ["session/set_mode"]);
        assert!(notices(&driver.read(&reply(&sent(&out)[0]["id"], None))).is_empty());
    }
}

#[test]
fn a_live_session_cannot_switch_into_or_out_of_auto() {
    for (started, picked) in [(Default, Auto), (Auto, Default), (Auto, Plan)] {
        let (mut driver, open) = open(started, false);
        let id = answer_open(&mut driver, &open["id"], started);
        driver.read(&reply(&id, None));
        let out = driver.say(Say::Mode {
            request: "change".into(),
            mode: picked,
        });
        assert_eq!(
            out,
            [Out::Ack {
                request_id: "change".into(),
                error: Some(
                    "Grok takes this permission mode only as it starts. Stop the session, then pick it.".into()
                ),
            }]
        );
        assert_eq!(driver.in_force.1, started);
    }
}

fn session_options() -> Value {
    json!({
        "sessionId": SESSION,
        "configOptions": [
            {
                "id": "model",
                "name": "Model",
                "type": "select",
                "currentValue": "grok-4.7",
                "options": [
                    {"value": "grok-4.7"},
                    {"value": "grok-4.7-build-fast"},
                    {"value": "grok-4.6"},
                    {"value": "grok-4.5"}
                ]
            },
            {
                "id": "reasoning_effort",
                "name": "Reasoning Effort",
                "category": "thought_level",
                "type": "select",
                "currentValue": "high",
                "options": [
                    {"value": "xhigh"},
                    {"value": "high"},
                    {"value": "medium"},
                    {"value": "low"}
                ]
            }
        ]
    })
}

fn config_set(requests: &[Value]) -> &Value {
    requests
        .iter()
        .find(|request| request["method"] == "session/set_config_option")
        .expect("reasoning effort")
}

/// Opening at High sets `reasoning_effort` before the first prompt. A later change sends it again. Default restores
/// the `currentValue` the session reported when it opened.
#[test]
fn high_is_set_before_the_first_prompt_and_again_when_it_changes() {
    let (mut driver, new) = start_session(Start {
        effort: Some(Effort::High),
        ..start()
    });
    assert!(sent(&driver.prompt("hello".into(), vec![])).is_empty());
    let out = driver.read(&json!({"jsonrpc":"2.0","id":new["id"],"result":session_options()}).to_string());
    let requests = sent(&out);
    assert!(requests.iter().any(|request| request["method"] == "session/set_mode"));
    let level = config_set(&requests);
    assert_eq!(level["params"]["configId"], "reasoning_effort");
    assert_eq!(level["params"]["value"], "high");
    assert!(!methods(&out).iter().any(|method| method == "session/prompt"));
    let mode_id = requests
        .iter()
        .find(|request| request["method"] == "session/set_mode")
        .expect("mode")["id"]
        .clone();
    let level_id = level["id"].clone();
    assert!(
        !methods(&driver.read(&reply(&mode_id, None)))
            .iter()
            .any(|method| method == "session/prompt")
    );
    assert_eq!(methods(&driver.read(&reply(&level_id, None))), ["session/prompt"]);

    let changed = sent(&driver.say(Say::Effort {
        request: "live".into(),
        effort: Some(Effort::Medium),
    }));
    assert_eq!(changed[0]["method"], "session/set_config_option");
    assert_eq!(changed[0]["params"]["configId"], "reasoning_effort");
    assert_eq!(changed[0]["params"]["value"], "medium");
    let mut updated_options = session_options()["configOptions"].clone();
    updated_options[1]["currentValue"] = json!("medium");
    let taken = driver.read(
        &json!({
            "jsonrpc":"2.0",
            "id": changed[0]["id"],
            "result": {"configOptions": updated_options}
        })
        .to_string(),
    );
    assert_eq!(
        taken,
        [Out::Ack {
            request_id: "live".into(),
            error: None
        }]
    );
    let update = driver.read(
        &json!({
            "jsonrpc":"2.0",
            "method":"session/update",
            "params":{
                "sessionId": SESSION,
                "update": {"sessionUpdate": "config_option_update", "configOptions": updated_options}
            }
        })
        .to_string(),
    );
    assert!(update.is_empty());

    let back = sent(&driver.say(Say::Effort {
        request: "default".into(),
        effort: None,
    }));
    assert_eq!(back[0]["params"]["configId"], "reasoning_effort");
    assert_eq!(back[0]["params"]["value"], "high");
}

/// A level the running model refuses is an error on the request. The session stays open.
#[test]
fn a_refused_reasoning_effort_acks_the_error() {
    let (mut driver, new) = open(Default, false);
    let out = driver.read(&json!({"jsonrpc":"2.0","id":new["id"],"result":session_options()}).to_string());
    let mode_id = sent(&out)
        .iter()
        .find(|request| request["method"] == "session/set_mode")
        .expect("mode")["id"]
        .clone();
    driver.read(&reply(&mode_id, None));
    let asked = sent(&driver.say(Say::Effort {
        request: "x".into(),
        effort: Some(Effort::Xhigh),
    }));
    assert_eq!(asked[0]["params"]["configId"], "reasoning_effort");
    assert_eq!(asked[0]["params"]["value"], "xhigh");
    let refused = driver.read(
        &json!({
            "jsonrpc":"2.0",
            "id": asked[0]["id"],
            "error": {"code": -32602, "message": "Invalid params", "data": "unknown reasoning_effort value"}
        })
        .to_string(),
    );
    assert_eq!(
        refused,
        [Out::Ack {
            request_id: "x".into(),
            error: Some("Grok thinks at low, medium, high or extra high, as its model lists them.".into())
        }]
    );
    let again = sent(&driver.say(Say::Effort {
        request: "again".into(),
        effort: Some(Effort::Low),
    }));
    assert_eq!(again[0]["params"]["value"], "low");
}

#[test]
fn a_reported_ask_mode_still_requires_auto_opening_confirmation() {
    let (mut driver, open) = open(Auto, false);
    assert!(sent(&driver.prompt("hello".into(), vec![])).is_empty());
    let out = driver.read(
        &json!({
            "jsonrpc":"2.0", "id":open["id"],
            "result":{"sessionId":SESSION,"modes":{"currentModeId":"ask"}}
        })
        .to_string(),
    );
    assert_eq!(methods(&out), ["session/set_mode"]);
    let request = &sent(&out)[0];
    assert_eq!(request["params"]["modeId"], "ask");
    let update = driver.read(
        &json!({
            "jsonrpc":"2.0", "method":"session/update",
            "params":{
                "sessionId":SESSION,
                "update":{"sessionUpdate":"current_mode_update","currentModeId":"ask"}
            }
        })
        .to_string(),
    );
    assert!(sent(&update).is_empty());
    let out = driver.read(&reply(&request["id"], None));
    assert_eq!(methods(&out), ["session/prompt"]);
    assert_eq!(driver.in_force.1, Auto);
}

#[test]
fn default_after_a_grok_model_change_uses_its_reported_level() {
    let (mut driver, new) = open(Default, false);
    driver.read(&json!({"jsonrpc":"2.0","id":new["id"],"result":session_options()}).to_string());
    let model = sent(&driver.say(Say::Model {
        request: "model".into(),
        model: Some("grok-4.6".into()),
    }));
    assert!(
        driver
            .say(Say::Effort {
                request: "default".into(),
                effort: None
            })
            .is_empty()
    );

    let mut options = session_options()["configOptions"].clone();
    options[0]["currentValue"] = json!("grok-4.6");
    options[1]["currentValue"] = json!("medium");
    options[1]["options"] = json!([{"value": "medium"}, {"value": "low"}]);
    let out = driver.read(
        &json!({
            "jsonrpc": "2.0", "id": model[0]["id"], "result": {"configOptions": options}
        })
        .to_string(),
    );
    let requests = sent(&out);
    let level = config_set(&requests);
    assert_eq!(level["params"]["configId"], "reasoning_effort");
    assert_eq!(level["params"]["value"], "medium");
}
