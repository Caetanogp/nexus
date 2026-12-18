use super::*;

mod images;
#[cfg(unix)]
mod peers;
mod validation;

fn driver(resume: bool) -> Driver {
    Driver::new(
        &Start {
            native_id: "saved",
            resume,
            ..start()
        },
        Profile::generic("Sample peer".to_owned()),
    )
}

fn frame(driver: &mut Driver, value: Value) -> Vec<Out> {
    driver.read(&value.to_string())
}

fn response(driver: &mut Driver, id: u64, result: Value) -> Vec<Out> {
    frame(driver, json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn user(text: &str) -> Say {
    Say::User {
        text: text.into(),
        images: Vec::new(),
    }
}

#[test]
fn generic_peer_uses_its_model_and_manages_its_mode() {
    let mut driver = Driver::new(
        &Start {
            mode: PermissionMode::BypassPermissions,
            model: Some("override"),
            effort: Some(Effort::High),
            ..start()
        },
        Profile::generic("Sample peer".to_owned()),
    );
    driver.require_launch_model("required");
    driver.startup_instructions(StartupInstructions::IgnoreEarlierMemory);
    let init = sent(&driver.open());
    assert_eq!(
        init[0]["params"]["clientCapabilities"],
        json!({"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false})
    );
    let open = sent(&response(&mut driver, 1, json!({"protocolVersion": 1})));
    assert_eq!(open[0]["method"], "session/new");
    assert!(open[0]["params"].get("_meta").is_none());
    assert_eq!(open[0]["params"]["mcpServers"], json!([]));

    assert!(driver.say(user("hello")).is_empty());
    let opened = response(
        &mut driver,
        2,
        json!({
            "sessionId": "sample",
            "modes": {"currentModeId": "plan"},
            "models": {"currentModelId": "configured"}
        }),
    );
    assert!(
        opened
            .iter()
            .any(|out| matches!(out, Out::Init {model: Some(model), ..} if model == "configured"))
    );
    assert!(opened.iter().any(
        |out| matches!(out, Out::Event(WbEvent::Notice { text, .. }) if text.contains("manages its own permission mode"))
    ));
    assert_eq!(driver.in_force.1, PermissionMode::Default);
    assert_eq!(methods(&opened), ["session/prompt"]);
    assert_eq!(
        sent(&opened)[0]["params"]["prompt"],
        json!([{"type": "text", "text": "hello"}])
    );
    assert_eq!(driver.live_steering(), Some(false));
    for say in [
        Say::Model {
            request: "model".into(),
            model: Some("override".into()),
        },
        Say::Effort {
            request: "effort".into(),
            effort: Some(Effort::High),
        },
        Say::Mode {
            request: "mode".into(),
            mode: PermissionMode::Plan,
        },
    ] {
        assert!(matches!(driver.say(say).as_slice(), [Out::Ack { error: Some(_), .. }]));
    }
    assert!(driver.plan_poll_at().is_none());
    assert!(driver.poll_plan().is_empty());
    assert!(
        frame(
            &mut driver,
            json!({"jsonrpc": "2.0", "id": "nexus-billing-1", "result": {"usage": 1}})
        )
        .is_empty()
    );
}

#[test]
fn generic_resume_requires_advertised_load_and_leaves_new_session_separate() {
    for capabilities in [
        json!(null),
        json!({}),
        json!({"loadSession": false}),
        json!({"loadSession": "true"}),
    ] {
        let mut driver = driver(true);
        driver.open();
        assert!(driver.say(user("must not send")).is_empty());
        let out = response(
            &mut driver,
            1,
            json!({"protocolVersion": 1, "agentCapabilities": capabilities}),
        );
        assert!(
            matches!(out.as_slice(), [Out::Event(WbEvent::Error { text, .. }), Out::Close]
            if text.contains("does not advertise session loading") && text.contains("separate new session"))
        );
    }

    for reply in [
        json!({"error": {"code": -32602, "message": "Unknown session"}}),
        json!({"error": {"code": -32000, "message": "Sign in required"}}),
        json!({"result": {"sessionId": "other"}}),
    ] {
        let mut driver = driver(true);
        driver.open();
        assert!(driver.say(user("must not send")).is_empty());
        let open = response(
            &mut driver,
            1,
            json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true}}),
        );
        assert_eq!(methods(&open), ["session/load"]);
        assert_eq!(sent(&open)[0]["params"]["sessionId"], "saved");
        let mut reply = reply;
        reply["jsonrpc"] = json!("2.0");
        reply["id"] = json!(2);
        let out = frame(&mut driver, reply);
        assert!(
            matches!(out.as_slice(), [Out::Event(WbEvent::Error { text, .. }), Out::Close]
            if text.contains("separate new session"))
        );
        assert!(driver.say(user("also must not send")).is_empty());
    }
}

fn permission(driver: &mut Driver, session: &str, options: Value) -> Vec<Out> {
    frame(
        driver,
        json!({
            "jsonrpc": "2.0",
            "id": "ask",
            "method": "session/request_permission",
            "params": {
                "sessionId": session,
                "toolCall": {"toolCallId": "read", "title": "Read sample", "kind": "read"},
                "options": options,
            },
        }),
    )
}

fn choice(id: &str, kind: &str) -> Value {
    json!({"optionId": id, "name": kind, "kind": kind})
}

fn approval(out: &[Out]) -> String {
    out.iter()
        .find_map(|item| match item {
            Out::Event(WbEvent::Approval {
                request_id,
                suggestions,
                ..
            }) => {
                assert!(suggestions.is_empty());
                Some(request_id.clone())
            }
            _ => None,
        })
        .expect("explicit approval")
}

fn allow(request_id: String, picked: Option<Value>) -> Say {
    Say::Allow {
        request_id,
        input: Value::Null,
        answers: None,
        remember: picked,
    }
}

fn outcome(out: &[Out]) -> Value {
    let replies = sent(out);
    assert_eq!(replies.len(), 1);
    replies[0]["result"]["outcome"].clone()
}

#[test]
fn generic_permissions_cancel_ambiguous_requests_and_use_only_the_offered_once_choice() {
    let mut driver = driver(false);
    driver.open();
    response(&mut driver, 1, json!({"protocolVersion": 1}));
    response(&mut driver, 2, json!({"sessionId": "sample"}));
    driver.say(user("run"));
    let yes = choice("allow-id", "allow_once");
    let no = choice("reject-id", "reject_once");
    let always = choice("always-id", "allow_always");
    let valid = json!([yes, no, always]);
    let cancelled = json!({"outcome": "cancelled"});
    for options in [
        Value::Null,
        json!([yes]),
        json!([no]),
        json!([yes, no, {"optionId": "missing-kind"}]),
        json!([yes, no, choice("unknown", "custom")]),
        json!([yes, no, choice("duplicate-kind", "allow_once")]),
        json!([yes, no, choice("duplicate-kind", "reject_once")]),
        json!([yes, choice("allow-id", "reject_once")]),
        json!([yes, choice("", "reject_once")]),
        json!([yes, {"optionId": 7, "kind": "reject_once"}]),
    ] {
        let out = permission(&mut driver, "sample", options);
        assert!(matches!(out.as_slice(), [Out::Reply(_)]));
        assert_eq!(outcome(&out), cancelled);
    }
    assert_eq!(
        outcome(&permission(&mut driver, "stale-session", valid.clone())),
        cancelled
    );

    for (picked, expected) in [
        (None, json!({"outcome": "selected", "optionId": "allow-id"})),
        (
            Some(json!("allow-id")),
            json!({"outcome": "selected", "optionId": "allow-id"}),
        ),
        (Some(json!("stale-id")), cancelled.clone()),
        (Some(json!("reject-id")), cancelled.clone()),
        (Some(json!("always-id")), cancelled.clone()),
    ] {
        let request_id = approval(&permission(&mut driver, "sample", valid.clone()));
        assert_eq!(outcome(&driver.say(allow(request_id.clone(), picked))), expected);
        assert!(driver.say(allow(request_id, None)).is_empty());
    }

    let request_id = approval(&permission(&mut driver, "sample", valid));
    let denied = driver.say(Say::Deny {
        request_id,
        message: None,
    });
    assert_eq!(
        outcome(&denied),
        json!({"outcome": "selected", "optionId": "reject-id"})
    );
}

#[test]
fn generic_client_services_are_refused_and_provider_errors_stay_visible() {
    let mut driver = driver(false);
    driver.open();
    response(&mut driver, 1, json!({"protocolVersion": 1}));
    response(&mut driver, 2, json!({"sessionId": "sample"}));
    for method in [
        "fs/read_text_file",
        "fs/write_text_file",
        "terminal/create",
        "terminal/output",
    ] {
        let request = json!({"jsonrpc": "2.0", "id": method, "method": method, "params": {}});
        let reply = sent(&frame(&mut driver, request));
        assert_eq!(reply[0]["id"], method);
        assert_eq!(reply[0]["error"]["code"], NO_SUCH_METHOD);
    }
    driver.say(user("run"));
    let error = frame(
        &mut driver,
        json!({"jsonrpc": "2.0", "id": 3, "error": {"code": -32603, "message": "rate limit"}}),
    );
    assert!(
        matches!(error.as_slice(), [Out::Result { error: Some(text), context_window: None, total_cost_usd: None, .. }]
        if text == "rate limit")
    );
}
