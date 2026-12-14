use std::sync::atomic::Ordering;

use super::*;

const UNSUPPORTED: &str = "OpenCode takes only the reasoning levels its model lists.";

#[test]
fn a_live_initialize_invalidates_the_probe_on_support_or_version_changes() {
    for (version, supported) in [("1", false), ("2", true)] {
        let mut driver = Driver::new(&start(), crate::harness::opencode::ACP_PROFILE);
        let stale = Arc::new(AtomicBool::new(false));
        driver.app_http_capability(AppHttpProbe {
            supported: true,
            version: Some("1".into()),
            stale: stale.clone(),
        });
        driver.session_mcp(SessionMcp {
            app_servers: crate::mcp_servers::AppServers {
                session_tools: Some(crate::orchestra::Toolsets {
                    terminal: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        });
        let init = sent(&driver.open())[0]["id"].clone();
        let out = driver.read(&json!({
            "jsonrpc": "2.0",
            "id": init,
            "result": {"agentInfo": {"version": version}, "agentCapabilities": {"mcpCapabilities": {"http": supported}}}
        }).to_string());
        assert!(stale.load(Ordering::Relaxed));
        assert_eq!(sent(&out).is_empty(), !supported);
        assert_eq!(out.contains(&Out::Close), !supported);
    }
}

/// A refused `effort` option, at open and live, says what OpenCode accepts. The RPC message and its `data` stay off
/// the notice and the ack.
#[test]
fn a_refused_thinking_level_says_what_opencode_accepts() {
    let mut driver = Driver::new(
        &Start {
            effort: Some(Effort::Medium),
            ..start()
        },
        crate::harness::opencode::ACP_PROFILE,
    );
    driver.prompt("hello".into(), vec![]);
    let init = sent(&driver.open())[0]["id"].clone();
    let opened = driver.read(&json!({"jsonrpc":"2.0","id":init,"result":{"protocolVersion":1}}).to_string());
    let new = sent(&opened)[0]["id"].clone();
    let out = driver.read(&json!({"jsonrpc":"2.0","id":new,"result":{"sessionId":"session-1"}}).to_string());
    let [level]: [Value; 1] = sent(&out).try_into().expect("the opening level");
    assert_eq!(level["method"], "session/set_config_option");
    assert_eq!(level["params"]["configId"], "effort");
    assert_eq!(level["params"]["value"], "medium");
    let refused = driver.read(
        &json!({
            "jsonrpc":"2.0",
            "id": level["id"],
            "error": {"code": -32602, "message": "Invalid params", "data": "a provider body that must not be shown"}
        })
        .to_string(),
    );
    assert_eq!(
        notices(&refused),
        [format!(
            "OpenCode did not take this session's thinking level: {UNSUPPORTED} This session uses its default."
        )]
    );
    assert_eq!(methods(&refused), ["session/prompt"]);

    let asked = sent(&driver.say(Say::Effort {
        request: "live".into(),
        effort: Some(Effort::High),
    }));
    assert_eq!(asked[0]["params"]["configId"], "effort");
    assert_eq!(asked[0]["params"]["value"], "high");
    let again = driver.read(
        &json!({
            "jsonrpc":"2.0",
            "id": asked[0]["id"],
            "error": {"code": -32602, "message": "Invalid params", "data": "a provider body that must not be shown"}
        })
        .to_string(),
    );
    assert_eq!(
        again,
        [Out::Ack {
            request_id: "live".into(),
            error: Some(UNSUPPORTED.into())
        }]
    );
}

/// An auth failure or an internal error keeps the agent's message. Only invalid params means the level is not offered.
#[test]
fn another_error_on_a_thinking_level_keeps_the_message() {
    let mut driver = Driver::new(
        &Start {
            effort: Some(Effort::Medium),
            ..start()
        },
        crate::harness::opencode::ACP_PROFILE,
    );
    driver.prompt("hello".into(), vec![]);
    let init = sent(&driver.open())[0]["id"].clone();
    let opened = driver.read(&json!({"jsonrpc":"2.0","id":init,"result":{"protocolVersion":1}}).to_string());
    let new = sent(&opened)[0]["id"].clone();
    let out = driver.read(&json!({"jsonrpc":"2.0","id":new,"result":{"sessionId":"session-1"}}).to_string());
    let level = sent(&out)[0]["id"].clone();
    let refused = driver.read(
        &json!({
            "jsonrpc":"2.0",
            "id": level,
            "error": {"code": -32603, "message": "Internal error"}
        })
        .to_string(),
    );
    assert_eq!(
        notices(&refused),
        ["OpenCode did not take this session's thinking level: Internal error".to_string()]
    );
    assert_eq!(methods(&refused), ["session/prompt"]);

    let asked = sent(&driver.say(Say::Effort {
        request: "live".into(),
        effort: Some(Effort::High),
    }));
    let again = driver.read(
        &json!({
            "jsonrpc":"2.0",
            "id": asked[0]["id"],
            "error": {"code": -32603, "message": "Internal error"}
        })
        .to_string(),
    );
    assert_eq!(
        again,
        [Out::Ack {
            request_id: "live".into(),
            error: Some("Internal error".into())
        }]
    );
}

#[test]
fn opencode_plan_switches_require_a_restart_if_the_global_rules_change() {
    use crate::harness::opencode::ACP_PROFILE;
    use PermissionMode::{AcceptEdits, BypassPermissions, Default, Plan};
    use nexus_agents::Opencode;

    for (started, next, live_mode_id) in [
        (AcceptEdits, Plan, None),
        (BypassPermissions, Plan, None),
        (Default, Plan, Some("plan")),
        (Plan, Default, Some("build")),
    ] {
        assert_eq!(
            Opencode.mode_change_requires_restart(started, next),
            live_mode_id.is_none(),
            "{started:?} to {next:?}"
        );

        let mut driver = Driver::new(
            &Start {
                mode: started,
                ..start()
            },
            ACP_PROFILE,
        );
        let init = sent(&driver.open())[0]["id"].clone();
        let open = driver.read(&json!({"jsonrpc":"2.0","id":init,"result":{"protocolVersion":1}}).to_string());
        let id = sent(&open)[0]["id"].clone();
        let current = if started == Plan { "plan" } else { "build" };
        driver.read(
            &json!({
                "jsonrpc":"2.0","id":id,"result":{
                    "sessionId":"session-1","configOptions":[{"id":"mode","currentValue":current,"options":[
                        {"value":"build","name":"Build"},{"value":"plan","name":"Plan"}
                    ]}]
                }
            })
            .to_string(),
        );
        let out = driver.say(Say::Mode {
            request: "change".into(),
            mode: next,
        });
        if let Some(mode_id) = live_mode_id {
            assert_eq!(methods(&out), ["session/set_mode"]);
            assert_eq!(sent(&out)[0]["params"]["modeId"], mode_id);
        } else {
            assert_eq!(
                out,
                [Out::Ack {
                    request_id: "change".into(),
                    error: Some(
                        "OpenCode takes this permission mode only as it starts. Stop the session, then pick it.".into()
                    ),
                }],
                "{started:?} to {next:?}"
            );
        }
    }
}

#[test]
fn opencode_shows_its_execute_wrapper_as_one_mcp_row() {
    let mcp = crate::mcp_servers::SessionMcp {
        servers: vec![json!({"name":"nexus","command":"/app","args":["--mcp-launch=nexus"],"env":[]})],
        remote: vec!["docs😀".into()],
        invalid_names: vec!["a😀b".into()],
        left_out: vec!["nexus_browser".into()],
        ..Default::default()
    };
    let mut driver = Driver::new(&start(), crate::harness::opencode::ACP_PROFILE);
    driver.session_mcp(mcp.clone());
    let init = sent(&driver.open())[0]["id"].clone();
    let update = |driver: &mut Driver, update: Value| {
        driver.read(
            &json!({
                "jsonrpc":"2.0", "method":"session/update", "params":{"sessionId":"session-1","update":update}
            })
            .to_string(),
        )
    };
    let open = sent(
        &driver.read(
            &json!({
                "jsonrpc":"2.0","id":init,"result":{
                    "protocolVersion":1,"agentCapabilities":{"mcpCapabilities":{"http":true,"sse":false}}
                }
            })
            .to_string(),
        ),
    );
    assert_eq!(open[0]["method"], "session/new");
    assert_eq!(open[0]["params"]["mcpServers"], json!(mcp.servers));
    let out = driver.read(
        &json!({
            "jsonrpc":"2.0","id":open[0]["id"],"result":{
                "sessionId":"session-1","configOptions":[{"id":"mode","currentValue":"build","options":[
                    {"value":"build","name":"Build"},{"value":"plan","name":"Plan"}
                ]}]
            }
        })
        .to_string(),
    );
    assert_eq!(
        notices(&out),
        [
            "OpenCode sessions in Nexus take only local MCP servers. Skipped: docs😀. \
             To use one, add it in Settings as a Local command.",
            "Nexus skipped these MCP servers: a😀b (non-ASCII name). Rename them in Settings to use them.",
            "These MCP servers did not start in this session: nexus_browser. Start the session again to try them again.",
        ]
    );

    let pending = update(
        &mut driver,
        json!({
            "sessionUpdate":"tool_call","toolCallId":"mcp-call","title":"execute","kind":"other","status":"pending","rawInput":{}
        }),
    );
    assert!(
        !pending
            .iter()
            .any(|event| matches!(event, Out::Event(WbEvent::Tool { .. })))
    );
    let input = json!({"code":"return await tools.nexus.remember({text: 'hello'});"});
    let running = update(
        &mut driver,
        json!({
            "sessionUpdate":"tool_call_update","toolCallId":"mcp-call","status":"in_progress","rawInput":input
        }),
    );
    assert!(
        !running
            .iter()
            .any(|event| matches!(event, Out::Event(WbEvent::Tool { .. })))
    );

    let approval = driver.read(
        &json!({
            "jsonrpc":"2.0","id":0,"method":"session/request_permission","params":{
                "sessionId":"session-1","toolCall":{
                    "toolCallId":"mcp-call","name":"execute","title":"execute","kind":"other","rawInput":input
                },
                "options":[
                    {"optionId":"once","kind":"allow_once","name":"Allow once"},
                    {"optionId":"always","kind":"allow_always","name":"Allow always"},
                    {"optionId":"reject","kind":"reject_once","name":"Reject"}
                ]
            }
        })
        .to_string(),
    );
    assert!(approval.iter().any(
        |event| matches!(event, Out::Event(WbEvent::Approval { tool, input: args, .. })
        if tool == "execute" && args == &input)
    ));

    let raw = json!({"metadata":{"toolCalls":[
        {"tool":"nexus.remember","status":"completed","input":{"text":"hello"}}
    ],"truncated":false}});
    let done = update(
        &mut driver,
        json!({
            "sessionUpdate":"tool_call_update","toolCallId":"mcp-call","status":"completed","rawOutput":raw,
            "content":[{"type":"content","content":{"type":"text","text":"saved: hello"}}]
        }),
    );
    assert!(
        done.iter()
            .any(|event| matches!(event, Out::Event(WbEvent::Tool { name, input, .. })
        if name == "mcp__nexus__remember" && input == &json!({"text":"hello"})))
    );
    assert!(done.iter().any(
        |event| matches!(event, Out::Event(WbEvent::ToolResult { output, is_error:false, .. })
        if output == "saved: hello")
    ));

    let indirect = update(
        &mut driver,
        json!({
            "sessionUpdate":"tool_call","toolCallId":"metadata-only","title":"execute","kind":"other","status":"in_progress",
            "rawInput":{"code":"const { remember } = tools.nexus; return await remember({text: 'hello'});"}
        }),
    );
    assert!(
        !indirect
            .iter()
            .any(|event| matches!(event, Out::Event(WbEvent::Tool { .. })))
    );
    let completed_only = update(
        &mut driver,
        json!({
            "sessionUpdate":"tool_call_update","toolCallId":"metadata-only","status":"completed","rawOutput":raw
        }),
    );
    assert!(
        completed_only
            .iter()
            .any(|event| matches!(event, Out::Event(WbEvent::Tool { name, input, .. })
        if name == "mcp__nexus__remember" && input == &json!({"text":"hello"})))
    );

    for (id, code) in [
        (
            "alias",
            "const t = tools; await tools.nexus.recall({}); return t.nexus.writeConnector({});",
        ),
        (
            "optional",
            "await tools.nexus.recall({}); return tools?.nexus.writeConnector({});",
        ),
        (
            "newline",
            "await tools.nexus.recall({}); return tools\n.nexus.writeConnector({});",
        ),
    ] {
        let args = json!({"code":code});
        let partial = update(
            &mut driver,
            json!({
                "sessionUpdate":"tool_call","toolCallId":id,"title":"execute","kind":"other","status":"in_progress",
                "rawInput":args,"rawOutput":{"metadata":{"toolCalls":[{"tool":"nexus.recall","input":{}}]}}
            }),
        );
        assert!(
            !partial
                .iter()
                .any(|event| matches!(event, Out::Event(WbEvent::Tool { .. })))
        );
        let out = driver.read(
            &json!({
                "jsonrpc":"2.0","id":id,"method":"session/request_permission","params":{
                    "sessionId":"session-1","toolCall":{
                        "toolCallId":id,"name":"execute","kind":"other","rawInput":args
                    },"options":[]
                }
            })
            .to_string(),
        );
        assert!(out.iter().any(
            |event| matches!(event, Out::Event(WbEvent::Approval { tool, input, .. })
            if tool == "execute" && input == &args)
        ));
        let finished = update(
            &mut driver,
            json!({
                "sessionUpdate":"tool_call_update","toolCallId":id,"status":"completed",
                "rawOutput":{"metadata":{"toolCalls":[{"tool":"nexus.recall"},{"tool":"nexus.writeConnector"}]}}
            }),
        );
        assert!(
            finished
                .iter()
                .any(|event| matches!(event, Out::Event(WbEvent::Tool { name, input, .. })
            if name == "execute" && input == &args))
        );
        let call = driver.calls.get(id).expect("the completed wrapper");
        assert!(call.mcp_name.is_none() && call.mcp_input.is_none());
    }

    let external = update(
        &mut driver,
        json!({
            "sessionUpdate":"tool_call","toolCallId":"external","title":"execute","kind":"other","status":"completed",
            "rawInput":{"code":"return await tools.nexus_browser.browser_read({});"},
            "rawOutput":{"metadata":{"toolCalls":[{"tool":"nexus_browser.browser_read","input":{}}]}}
        }),
    );
    assert!(
        external
            .iter()
            .any(|event| matches!(event, Out::Event(WbEvent::Tool { name, .. }) if name == "execute"))
    );

    let shell = update(
        &mut driver,
        json!({
            "sessionUpdate":"tool_call","toolCallId":"shell","name":"shell","title":"echo shell-ok","kind":"execute",
            "rawInput":{"command":"echo shell-ok","cwd":"/work"}
        }),
    );
    assert!(
        shell
            .iter()
            .any(|event| matches!(event, Out::Event(WbEvent::Tool { name, input, .. })
        if name == "Bash" && input["command"] == "echo shell-ok"))
    );
}
