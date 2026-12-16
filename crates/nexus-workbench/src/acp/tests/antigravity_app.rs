use super::*;

#[test]
fn antigravity_checks_the_live_version_without_an_http_advertisement() {
    for (version, offered) in [("1.5.23", false), ("1.5.24", true)] {
        let mut driver = antigravity(&start());
        driver.session_mcp(SessionMcp {
            servers: vec![json!({"name": crate::orchestra::SERVER, "type": "http"})],
            app_servers: crate::mcp_servers::AppServers {
                tool_access: crate::orchestra::AppToolAccess::NoTerminal,
                session_tools: Some(crate::orchestra::Toolsets {
                    crew: true,
                    report: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        });
        let initialize = sent(&driver.open())[0]["id"].clone();
        let out = driver.read(
            &json!({"jsonrpc":"2.0","id":initialize,"result":{"protocolVersion":1,"agentInfo":{"version":version}}})
                .to_string(),
        );
        assert_eq!(methods(&out), ["session/new"]);
        assert_eq!(out.contains(&Out::AppToolsUnavailable), !offered);
        let open = &sent(&out)[0]["params"];
        assert_eq!(
            open["mcpServers"].as_array().expect("MCP servers").len(),
            usize::from(offered)
        );
        let append = open["_meta"]["antigravity"]["systemPrompt"]["append"]
            .as_str()
            .expect("Antigravity system prompt");
        assert!(append.contains("viewer link"));
        for hint in ["Call list_projects", "report_to_parent"] {
            assert_eq!(append.contains(hint), offered, "{version}: {hint}");
        }
        assert!(append.contains("run_command"));
        assert!(!append.contains("terminal_"));
    }
}

#[test]
fn antigravity_normalizes_both_mcp_call_formats_for_passed_servers() {
    let normalize = ACP_PROFILE.mcp_tool_name.expect("Antigravity's MCP tool names");
    let servers = ["nexus".into(), "nexus_app".into()];
    let arguments = json!({"prompt": "Fixture child"});
    let call = json!({
        "name": "call_mcp_tool",
        "rawInput": {"ServerName": "nexus_app", "ToolName": "start_session", "Arguments": arguments},
    });

    let tool = normalize(&call, &servers).expect("a passed server");
    assert_eq!(tool.name, "mcp__nexus_app__start_session");
    assert_eq!(tool.input.as_deref(), Some(&arguments));

    let legacy = json!({"name": "mcp_nexus_app_start_session", "rawInput": arguments});
    let tool = normalize(&legacy, &servers).expect("a passed server");
    assert_eq!(tool.name, "mcp__nexus_app__start_session");
    assert!(tool.input.is_none());

    let tool = normalize(&call, &[]).expect("an unlaunched reserved name");
    assert_eq!(tool.name, "call_mcp_tool");
    assert_eq!(tool.input.as_deref(), Some(&call["rawInput"]));
}

fn wrapped_call(server: &str, tool: &str, input: &Value) -> Value {
    json!({
        "sessionUpdate": "tool_call", "toolCallId": "call", "kind": "execute",
        "name": "call_mcp_tool", "title": format!("MCP Tool {tool}"),
        "status": "in_progress",
        "rawInput": {"ServerName": server, "ToolName": tool, "Arguments": input},
    })
}

fn tool_permission(call: &Value) -> String {
    json!({
        "jsonrpc": "2.0", "id": "approval", "method": "session/request_permission",
        "params": {"sessionId": SESSION, "toolCall": call, "options": []},
    })
    .to_string()
}

#[test]
fn antigravity_displays_agent_owned_mcp_tools_in_approvals_and_rows() {
    for (server, tool, input, outside_browser) in [
        ("github", "delete_repo", json!({"repo": "example"}), false),
        ("playwright", "browser_tabs", json!({}), true),
    ] {
        let mut driver = antigravity(&start());
        opened(&mut driver);
        let name = format!("mcp__{server}__{tool}");
        let call = wrapped_call(server, tool, &input);
        let out = driver.read(&tool_permission(&call));
        assert!(out.iter().any(|item| matches!(
            item, Out::Event(WbEvent::Tool { name: shown, input: args, .. })
                if shown == &name && args == &input
                    && crate::browser_routing::outside_tool(shown) == outside_browser
        )));
        assert!(out.iter().any(|item| matches!(
            item, Out::Event(WbEvent::Approval { tool, input: args, .. })
                if tool == &name && args == &input
        )));
        assert!(sent(&out).is_empty());
    }
}

#[test]
fn antigravity_shows_raw_input_when_a_wrapped_mcp_call_is_malformed() {
    let mut malformed = vec![
        None,
        Some(json!(["not an object"])),
        Some(json!({"ToolName": "delete_repo"})),
        Some(json!({"ServerName": "github"})),
    ];
    for invalid in [
        json!(""),
        json!(7),
        json!("bad__name"),
        json!("_bad"),
        json!("a b"),
        json!("a\nb"),
    ] {
        malformed.push(Some(json!({"ServerName": invalid, "ToolName": "delete_repo"})));
        malformed.push(Some(json!({"ServerName": "github", "ToolName": invalid})));
    }
    for raw in malformed {
        let mut driver = antigravity(&start());
        opened(&mut driver);
        let mut call = wrapped_call("github", "delete_repo", &json!({}));
        let input = raw.unwrap_or_else(|| {
            call.as_object_mut().expect("tool call").remove("rawInput");
            Value::Null
        });
        if call.get("rawInput").is_some() {
            call["rawInput"] = input.clone();
        }
        let out = driver.read(&tool_permission(&call));
        assert!(
            out.iter().any(|item| matches!(
                item, Out::Event(WbEvent::Tool { name, input: args, .. })
                    if name == "call_mcp_tool" && args == &input
            )),
            "{call}"
        );
        assert!(
            out.iter().any(|item| matches!(
                item, Out::Event(WbEvent::Approval { tool, input: args, .. })
                    if tool == "call_mcp_tool" && args == &input
            )),
            "{call}"
        );
        assert!(sent(&out).is_empty());
    }
}

#[test]
fn antigravity_approval_uses_the_tools_name_and_arguments_from_the_permission_frame() {
    let mut driver = antigravity(&start());
    driver.session_mcp(SessionMcp {
        servers: vec![json!({"name": crate::orchestra::SERVER})],
        ..SessionMcp::default()
    });
    opened(&mut driver);
    let first = wrapped_call("nexus_app", "start_session", &json!({"prompt": "draft"}));
    driver.read(
        &json!({
            "jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": SESSION, "update": first},
        })
        .to_string(),
    );

    let input = json!({"session_ids": ["real"]});
    let asked = wrapped_call("nexus_app", "wait_sessions", &input);
    let out = driver.read(&tool_permission(&asked));
    assert!(out.iter().any(|item| matches!(
        item, Out::Event(WbEvent::Approval { tool, input: args, .. })
            if tool == "mcp__nexus_app__wait_sessions" && args == &input
    )));
    assert!(sent(&out).is_empty());
}

#[test]
fn antigravity_replays_recorded_mcp_approvals_and_tool_rows() {
    let mut driver = antigravity(&Start {
        mode: PermissionMode::BypassPermissions,
        ..start()
    });
    driver.session_mcp(SessionMcp {
        servers: vec![json!({"name": crate::orchestra::SERVER, "type": "http"})],
        ..SessionMcp::default()
    });
    let mut out = driver.open();
    let mut prompts = ["Start the fixture session.", "Wait for the fixture session."].into_iter();
    for line in include_str!("../../../tests/fixtures/agy-1.5.29-acp-mcp.jsonl").lines() {
        let read = driver.read(line);
        for item in &read {
            match item {
                Out::Init { .. } | Out::Result { .. } => {
                    if let Some(text) = prompts.next() {
                        out.extend(driver.say(Say::User {
                            text: text.into(),
                            images: Vec::new(),
                        }));
                    }
                }
                Out::Event(WbEvent::Approval { request_id, .. }) => {
                    assert!(sent(&read).is_empty());
                    out.extend(driver.say(Say::Allow {
                        request_id: request_id.clone(),
                        input: json!({}),
                        answers: None,
                        remember: None,
                    }));
                }
                _ => {}
            }
        }
        out.extend(read);
    }

    let expected = [
        ("mcp__nexus_app__start_session", json!({"prompt": "Fixture child"})),
        (
            "mcp__nexus_app__wait_sessions",
            json!({"session_ids": ["stub-session"]}),
        ),
    ];
    let rows: Vec<_> = out
        .iter()
        .filter_map(|item| match item {
            Out::Event(WbEvent::Tool { name, input, .. }) => Some((name.as_str(), input.clone())),
            _ => None,
        })
        .collect();
    let approvals: Vec<_> = out
        .iter()
        .filter_map(|item| match item {
            Out::Event(WbEvent::Approval { tool, input, .. }) => Some((tool.as_str(), input.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(rows, expected);
    assert_eq!(approvals, expected);
    let replies = sent(&out);
    assert_eq!(
        replies
            .iter()
            .filter(|message| message["method"] == "session/prompt")
            .count(),
        2
    );
    let decisions: Vec<_> = replies
        .iter()
        .filter(|message| message["id"].is_string())
        .map(|message| (&message["id"], &message["result"]["outcome"]["optionId"]))
        .collect();
    assert_eq!(
        decisions,
        [(&json!("1"), &json!("allow")), (&json!("2"), &json!("allow"))]
    );
}
