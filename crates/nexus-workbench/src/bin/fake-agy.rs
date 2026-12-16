//! A stand-in for `agy acp`, for the workbench's tests: the same ACP lines in and out (acp.rs), with a fixture model. Each
//! prompt is answered with `You said: <prompt>`. A prompt with the word `run` first asks to run `ls`
//! (`session/request_permission`), in every mode, as agy asks before a command, and runs it when allowed.
//!
//! Its `session/new` answer offers the modes `default`, `accept-edits`, `auto` and `plan`. With `FAKE_AGY_NO_AUTO`
//! set, it offers no `auto`, and refuses it as agy 1.5.10 refuses a Gemini Enterprise account. With
//! `FAKE_AGY_REFUSE_AUTO` set, it lists `auto` and still refuses it, as agy 1.5.10 also did there. Each mode it takes is
//! a line of `FAKE_AGY_DIR/modes`, each start's arguments a JSON line of `FAKE_AGY_DIR/args`, and each conversation
//! it loads a line of `FAKE_AGY_DIR/loads`, and each start's `OPENCODE_DISABLE_PROJECT_CONFIG` a line of
//! `FAKE_AGY_DIR/project_config_off`, and its `OPENCODE_CONFIG_CONTENT` a line of `FAKE_AGY_DIR/opencode_config`. With `FAKE_AGY_SIGNED_OUT` set, it answers `session/new`, `session/load`
//! and `authenticate` with ACP's auth-required error, as agy does with no Google sign-in.
//! Set `FAKE_AGY_VERSION` to report an ACP version without advertising MCP capabilities.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

#[path = "fake-agy/app_http.rs"]
mod app_http;

/// The JSON-RPC id of the one approval it asks for at a time.
const ASK: &str = "agy-ask";
const GROK_MODELS: [(&str, &str); 2] = [("grok-build", "Grok Build"), ("grok-alt", "Grok Alt")];

fn main() {
    if let Ok(path) = std::env::var("FAKE_LAUNCH_RECORD") {
        let session_id = std::env::var("NEXUS_SESSION_ID").ok();
        let staged = format!("{path}.tmp");
        std::fs::write(&staged, json!({"env": {"NEXUS_SESSION_ID": session_id}}).to_string())
            .expect("write launch record");
        std::fs::rename(staged, path).expect("save launch record");
    }
    let grok_dir = std::env::var("FAKE_GROK_DIR").ok();
    let grok = grok_dir.is_some();
    let mut app_tools = None;
    let ask_id = if grok { json!(0) } else { json!(ASK) };
    let folder = std::path::PathBuf::from(
        grok_dir
            .or_else(|| std::env::var("FAKE_AGY_DIR").ok())
            .unwrap_or_else(|| ".".into()),
    );
    let append = |name: &str, line: &str| {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(folder.join(name))
            .unwrap_or_else(|e| panic!("{e}"));
        let _ = writeln!(file, "{line}");
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let agy_version = std::env::var("FAKE_AGY_VERSION").ok();
    if grok {
        assert!(std::env::var_os("XAI_API_KEY").is_none());
        assert_eq!(std::env::var("GROK_DISABLE_API_KEY_AUTH").as_deref(), Ok("true"));
        if args == ["inspect", "--json"] {
            let config = folder.join("config.toml");
            let layers: Vec<_> = config.is_file().then(|| json!({"path":config})).into_iter().collect();
            println!(
                "{}",
                json!({"loginPolicy": {"apiKeyAuthDisabled": true}, "configSources": {"layers": layers}})
            );
            return;
        }
        assert_eq!(args, ["agent", "--no-leader", "stdio"]);
    }
    append("args", &json!(args).to_string());
    // OpenCode's limit on the project's own config (`claude_trust.rs`): its value, or an empty line when unset.
    append(
        "project_config_off",
        &std::env::var("OPENCODE_DISABLE_PROJECT_CONFIG").unwrap_or_default(),
    );
    // The config OpenCode reads over the person's own (harness/opencode.rs `with_mode`), or an empty line when unset.
    append(
        "opencode_config",
        &std::env::var("OPENCODE_CONFIG_CONTENT").unwrap_or_default(),
    );
    let auto = std::env::var_os("FAKE_AGY_NO_AUTO").is_none();
    let takes_auto = auto && std::env::var_os("FAKE_AGY_REFUSE_AUTO").is_none();
    let signed_out = std::env::var_os("FAKE_AGY_SIGNED_OUT").is_some();
    let mut modes = vec!["default", "accept-edits", "plan"];
    if auto {
        modes.insert(2, "auto");
    }
    if grok {
        modes = vec!["ask", "plan"];
    }
    // As OpenCode 2.3: its primary agents are its modes, it opens on the config's `default_agent`, and it reports the
    // mode only as its `mode` option.
    let opencode: Option<Value> = std::env::var("OPENCODE_CONFIG_CONTENT")
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    let steering = opencode.is_some() && std::env::var_os("FAKE_OPENCODE_NO_STEERING").is_none();
    let steer_reply = std::env::var("FAKE_ACP_STEER_REPLY").unwrap_or_default();
    if opencode.is_some() {
        modes = vec!["build", "plan", "ask"];
    }
    let opens_in = opencode
        .as_ref()
        .and_then(|config| config["default_agent"].as_str())
        .and_then(|agent| modes.iter().copied().find(|mode| *mode == agent))
        .unwrap_or(modes[0]);
    if opencode.is_some() && opens_in != modes[0] {
        append("modes", opens_in);
    }
    let mut out = std::io::stdout();
    let mut say = |value: Value| {
        let _ = writeln!(out, "{value}");
        let _ = out.flush();
    };
    let update =
        |update: Value| json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": update } });
    // The prompt waiting for the person's answer: its id and its text.
    let mut waiting: Option<(Value, String)> = None;
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let params = &message["params"];
        let answer = |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
        let end = |id: &Value, text: &str, stop: &str| json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": stop, "usage": { "inputTokens": 10, "outputTokens": text.len() } } });
        match message.get("method").and_then(Value::as_str) {
            Some("initialize") if grok => {
                if folder.join("billing-init-eof").exists() {
                    return;
                }
                let mut methods = vec![json!({"id": "grok.com"})];
                if folder.join("billing-auth-required").exists() {
                    methods[0]["required"] = json!(true);
                }
                if std::env::var_os("FAKE_GROK_CACHED_LOGIN").is_some() {
                    methods.insert(0, json!({"id":"cached_token"}));
                }
                if std::env::var_os("FAKE_GROK_KEY").is_some() {
                    methods.push(json!({"id": "xai.api_key"}));
                }
                say(answer(json!({"protocolVersion": 1, "agentCapabilities": {
                        "loadSession": true,
                        "mcpCapabilities": {"http": true},
                        "_meta":{"x.ai/hooks":{"blockingEvents":["pre_tool_use"],"decisions":["deny"]}}
                    }, "agentInfo": {"version": "1.0.100-fixture"}, "authMethods": methods})));
            }
            Some("_x.ai/billing") if grok => {
                append("billing", "request");
                let mode = std::fs::read_to_string(folder.join("billing-mode")).unwrap_or_default();
                if mode.trim() == "quiet" {
                    say(update(
                        json!({"sessionUpdate":"agent_message_chunk", "content":{"type":"text","text":"Own turn"}}),
                    ));
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                    while !folder.join("quiet-reply").exists() && std::time::Instant::now() < deadline {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                }
                match mode.trim() {
                    "hang" => {}
                    "auth" => say(
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"Authentication required"}}),
                    ),
                    "missing" => {
                        say(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}))
                    }
                    "failed" => say(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32001,"message":"Failed"}})),
                    "server-error" => {
                        say(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"Server error"}}))
                    }
                    "malformed" => say(answer(json!({"config":"wrong"}))),
                    mode => say(answer(json!({
                        "config": {"creditUsagePercent": 9.0,
                            "currentPeriod": {"type":"USAGE_PERIOD_TYPE_WEEKLY","end":if mode == "expired" { "1970-01-01T00:00:01Z" } else { "2099-12-03T20:05:30.101+00:00" }},
                            "isUnifiedBillingUser":true},
                        "subscription_tier":"Free"
                    }))),
                }
            }
            Some("initialize") => {
                let mut initialized = if let Some(version) = &agy_version {
                    // agy 1.5.24 takes HTTP MCP servers without advertising mcpCapabilities.
                    let running = std::env::var_os("NEXUS_SESSION_ID").is_some();
                    let mut initialized = json!({"protocolVersion":1,"agentCapabilities":{"loadSession":true}});
                    if !running || std::env::var_os("FAKE_AGY_NO_LIVE_VERSION").is_none() {
                        initialized["agentInfo"] = json!({"name":"fake agy","version":version});
                    }
                    initialized
                } else {
                    json!({
                        "protocolVersion": 1,
                        "agentInfo": { "name": "fake agy", "version": "0.0.0-fake" },
                        "agentCapabilities": {
                            "mcpCapabilities": { "http": std::env::var_os("FAKE_AGY_NO_HTTP").is_none() }
                        }
                    })
                };
                if steering {
                    initialized["_meta"] = json!({"steering":{"supported":true}});
                }
                say(answer(initialized));
            }
            Some("session/new" | "session/load" | "authenticate") if signed_out => say(
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": "Authentication required" } }),
            ),
            Some(method @ ("session/new" | "session/load")) => {
                if let Some(servers) = params.get("mcpServers").and_then(Value::as_array) {
                    let names_and_types: Vec<_> = servers
                        .iter()
                        .map(|server| json!({"name": server["name"], "type": server["type"]}))
                        .collect();
                    append("mcp_servers", &json!(names_and_types).to_string());
                    if std::env::var_os("FAKE_AGY_RECORD_APP_ENDPOINT").is_some()
                        && let Some(app) = servers.iter().find(|server| server["name"] == "nexus_app")
                    {
                        append("app-endpoint", &app.to_string());
                    }
                }
                let session = params["sessionId"].as_str().unwrap_or("fake-agy-session");
                if method == "session/load" {
                    append("loads", session);
                }
                if grok {
                    append("session-meta", &params["_meta"].to_string());
                    let mut model = json!({"id":"model","type":"select","currentValue":GROK_MODELS[0].0});
                    if std::env::var_os("FAKE_GROK_NO_MODEL_OPTIONS").is_none() {
                        model["options"] =
                            json!(GROK_MODELS.map(|(value, name)| json!({"value": value, "name": name})));
                    }
                    let efforts = ["xhigh", "high", "medium", "low"].map(|value| json!({"value": value}));
                    say(answer(json!({
                        "sessionId": session,
                        "models": {
                            "currentModelId": GROK_MODELS[0].0,
                            "availableModels": GROK_MODELS.map(|(model, name)| json!({"modelId": model, "name": name})),
                        },
                        "configOptions": [
                            model,
                            {
                                "id": "reasoning_effort",
                                "type": "select",
                                "currentValue": "high",
                                "options": efforts,
                            },
                        ],
                        "modes": null,
                    })));
                    if std::env::var_os("FAKE_GROK_APP_TOOLS").is_some() {
                        let app = app_http::App::new(&params["mcpServers"], params["_meta"]["autoMode"] == true);
                        app.request("initialize", json!({"protocolVersion":"2025-03-26"}));
                        let listed = app.request("tools/list", json!({}));
                        append("app-tools", &listed.to_string());
                        say(json!({"jsonrpc":"2.0","method":"_x.ai/mcp/server_status","params":{
                            "sessionId":session,"name":"nexus_app","status":"ready"
                        }}));
                        app_tools = Some(app);
                    }
                    continue;
                }
                if agy_version.is_some() {
                    append("session-meta", &params["_meta"].to_string());
                    if std::env::var_os("FAKE_AGY_APP_TOOLS").is_some()
                        && params["mcpServers"]
                            .as_array()
                            .is_some_and(|servers| servers.iter().any(|server| server["name"] == "nexus_app"))
                    {
                        let app = app_http::App::new(&params["mcpServers"], false);
                        app.request("initialize", json!({"protocolVersion":"2025-03-26"}));
                        let listed = app.request("tools/list", json!({}));
                        append("app-tools", &listed.to_string());
                        app_tools = Some(app);
                    }
                }
                let available: Vec<Value> = modes.iter().map(|mode| json!({ "id": mode, "name": mode })).collect();
                let options: Vec<Value> = modes
                    .iter()
                    .map(|mode| json!({ "value": mode, "name": mode }))
                    .collect();
                let mut opened = json!({
                    "sessionId": session,
                    "modes": { "currentModeId": opens_in, "availableModes": available },
                    "configOptions": [
                        { "id": "model", "type": "select", "currentValue": "fake-gemini", "options": [{ "value": "fake-gemini" }] },
                        { "id": "mode", "type": "select", "currentValue": opens_in, "options": options },
                    ],
                });
                if opencode.is_some()
                    && let Some(fields) = opened.as_object_mut()
                {
                    fields.remove("modes");
                }
                say(answer(opened));
            }
            Some("session/set_mode") => {
                let mode = params["modeId"].as_str().unwrap_or_default();
                if grok && mode == "plan" && std::env::var_os("FAKE_GROK_REFUSE_PLAN").is_some() {
                    say(
                        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": "Plan refused by stand-in" } }),
                    );
                } else if modes.contains(&mode) && (mode != "auto" || takes_auto) {
                    append("modes", mode);
                    say(answer(json!({})));
                } else {
                    say(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602,
                        "message": "Auto mode is not available: it needs the OS terminal sandbox and may not be rolled out to you yet" } }));
                }
            }
            Some("session/set_config_option") if grok => match params["configId"].as_str() {
                Some("model") => {
                    let model = params["value"].as_str().unwrap_or_default();
                    append("models", model);
                    if GROK_MODELS.iter().any(|(value, _)| *value == model) {
                        say(answer(json!({})));
                    } else {
                        say(
                            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"Model refused by stand-in"}}),
                        );
                    }
                }
                // The same option `session/new` lists.
                // A value outside low, medium, high, and xhigh is the error Grok returns.
                Some("reasoning_effort") => {
                    let level = params["value"].as_str().unwrap_or_default();
                    append("efforts", level);
                    if ["low", "medium", "high", "xhigh"].contains(&level) {
                        say(answer(json!({})));
                    } else {
                        say(
                            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"Invalid params","data":"unknown reasoning_effort value"}}),
                        );
                    }
                }
                _ => panic!(
                    "Grok stand-in got configId {}, which session/new does not list",
                    params["configId"]
                ),
            },
            Some("session/set_config_option") => say(answer(json!({}))),
            Some("_session/steering") if steering => {
                let text = prompt_text(params);
                append("steers", &text);
                match (waiting.is_some(), steer_reply.as_str()) {
                    (_, "hold") => {}
                    (_, "error") => say(json!({
                        "jsonrpc":"2.0", "id":id, "error":{"code":-32603,"message":"Steer refused"}
                    })),
                    (false, _) | (_, "promptRequired") => {
                        say(answer(json!({"outcome":"promptRequired", "reason":"noRunningTurn"})));
                    }
                    (true, _) => {
                        say(answer(json!({"outcome":"injected"})));
                        say(update(json!({
                            "sessionUpdate":"agent_message_chunk",
                            "content":{"type":"text","text":format!("Steered input: {text}\n")}
                        })));
                    }
                }
            }
            Some("session/prompt") => {
                if grok {
                    append("prompts", &params["prompt"].to_string());
                }
                let prompt_body = prompt_text(params);
                let text = prompt_body.lines().next().unwrap_or_default().to_string();
                if !grok
                    && std::env::var_os("FAKE_AGY_LIST_ON_PROMPT").is_some()
                    && let Some(app) = &app_tools
                {
                    append("prompt-tools", &app.request("tools/list", json!({})).to_string());
                }
                if grok && std::env::var_os("FAKE_GROK_BIND_FAILURE").is_some() {
                    let session_id = params["sessionId"].as_str().expect("ACP session id");
                    say(update(json!({
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "I will read the changelog."}
                    })));
                    say(update(json!({
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "read-file",
                        "title": "read_file",
                        "status": "failed",
                        "rawOutput": {
                            "error": "tool_execution_failed",
                            "message": format!("workspace session not found: {session_id} — call bind_local_session() first")
                        }
                    })));
                    waiting = Some((id, text));
                } else if grok
                    && let Some(app) = &app_tools
                    && let Some((tool, args)) = app_http::call(&text)
                {
                    let name = format!("nexus_app__{tool}");
                    let call = json!({
                        "toolCallId": "app-tool", "kind": "other", "title": name,
                        "rawInput": {"variant": "UseTool", "tool_name": name, "tool_input": args}
                    });
                    if app.auto {
                        let mut started = call;
                        started["sessionUpdate"] = json!("tool_call");
                        say(update(started));
                        say(update(app_http::run(app, tool, args, &append)));
                        say(end(&id, &text, "end_turn"));
                    } else {
                        say(
                            json!({"jsonrpc":"2.0","id":ask_id,"method":"session/request_permission",
                            "params":{"sessionId":params["sessionId"],"toolCall":call,"options":[
                                {"optionId":"always-allow","kind":"allow_always"},{"optionId":"allow-once","kind":"allow_once"}
                            ]}}),
                        );
                        waiting = Some((id, text));
                    }
                } else if app_tools.is_some() && text == "list projects" {
                    let call = json!({
                        "toolCallId":"app-projects", "kind":"execute", "name":"call_mcp_tool",
                        "title":"MCP Tool list_projects",
                        "rawInput":{"ServerName":"nexus_app","ToolName":"list_projects","Arguments":{}}
                    });
                    say(
                        json!({"jsonrpc":"2.0","id":ask_id,"method":"session/request_permission",
                        "params":{"sessionId":params["sessionId"],"toolCall":call,"options":[
                            {"optionId":"allow","kind":"allow_once"},{"optionId":"reject","kind":"reject_once"}
                        ]}}),
                    );
                    waiting = Some((id, text));
                } else if text.split_whitespace().any(|word| word == "run") {
                    let call = json!({ "toolCallId": "call-ls", "kind": "execute", "title": "ls", "status": "pending", "rawInput": { "command": "ls" } });
                    let options = if grok {
                        json!([{"optionId":"always-allow","kind":"allow_always"}, {"optionId":"allow-once","kind":"allow_once"},
                            {"optionId":"reject-once","kind":"reject_once"}, {"optionId":"reject-always","kind":"reject_always"}])
                    } else {
                        json!([{"optionId":"allow","kind":"allow_once"}, {"optionId":"reject","kind":"reject_once"}])
                    };
                    say(
                        json!({"jsonrpc":"2.0","id":ask_id,"method":"session/request_permission",
                        "params":{"sessionId":params["sessionId"],"toolCall":call,"options":options}}),
                    );
                    waiting = Some((id, text));
                } else {
                    say(update(
                        json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": format!("You said: {text}") } }),
                    ));
                    say(end(&id, &text, "end_turn"));
                }
            }
            Some("session/cancel") => {
                if let Some((prompt, text)) = waiting.take() {
                    if grok {
                        append("cancels", "session/cancel");
                        say(
                            json!({"jsonrpc":"2.0","id":prompt,"result":{"stopReason":"cancelled","_meta":{"cancellationCategory":"MidTurnAbort"}}}),
                        );
                    } else {
                        say(end(&prompt, &text, "cancelled"));
                    }
                }
            }
            Some(_) if !id.is_null() => {
                say(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "not offered" } }))
            }
            Some(_) => {}
            // The person's answer to the approval.
            None if id == ask_id => {
                let Some((prompt, text)) = waiting.take() else {
                    continue;
                };
                let selected = message.pointer("/result/outcome/optionId").and_then(Value::as_str);
                if grok {
                    append("decisions", &message.to_string());
                    if selected == Some("reject-once") {
                        say(
                            json!({"jsonrpc":"2.0","id":prompt,"result":{"stopReason":"cancelled","_meta":{"cancellationCategory":"PermissionRejected"}}}),
                        );
                        continue;
                    }
                    assert_eq!(selected, Some("allow-once"));
                }
                if grok
                    && let Some(app) = &app_tools
                    && let Some((tool, args)) = app_http::call(&text)
                {
                    say(update(app_http::run(app, tool, args, &append)));
                    say(end(&prompt, &text, "end_turn"));
                    continue;
                }
                if text == "list projects"
                    && let Some(app) = &app_tools
                {
                    if !matches!(selected, Some("allow" | "allow-once")) {
                        say(end(&prompt, &text, "cancelled"));
                        continue;
                    }
                    let result = app.request("tools/call", json!({"name":"list_projects","arguments":{}}));
                    assert_eq!(result["isError"], false);
                    append("app-call", &result.to_string());
                    say(update(
                        json!({"sessionUpdate":"tool_call_update","toolCallId":"app-projects",
                        "status":"completed","rawOutput":{"type":"MCP","tool_name":"list_projects","server_name":"nexus_app",
                        "output":{"OkayOutput":"Projects listed"}}}),
                    ));
                    say(end(&prompt, &text, "end_turn"));
                    continue;
                }
                let allowed = matches!(selected, Some("allow" | "allow-once"));
                if allowed
                    && !grok
                    && std::env::var_os("FAKE_AGY_TRY_CREW").is_some()
                    && let Some(app) = &app_tools
                {
                    let terminal = app.request_rpc("tools/call", json!({
                        "name":"terminal_run","arguments":{"command":"printf ignored","request_id":"terminal-attempt"}
                    }));
                    append("terminal-attempt", &terminal.to_string());
                    let crew = app.request("tools/call", json!({
                        "name":"start_session","arguments":{"prompt":"Test that a stale launch cannot start a subsession"}
                    }));
                    append("crew-attempt", &crew.to_string());
                }
                let status = if allowed { "completed" } else { "failed" };
                say(update(
                    json!({ "sessionUpdate": "tool_call_update", "toolCallId": "call-ls", "status": status, "rawOutput": "notes.txt" }),
                ));
                say(update(
                    json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": format!("You said: {text}") } }),
                ));
                say(end(&prompt, &text, "end_turn"));
            }
            None => {}
        }
    }
}

fn prompt_text(params: &Value) -> String {
    params["prompt"]
        .as_array()
        .and_then(|parts| parts.iter().rev().find_map(|part| part["text"].as_str()))
        .unwrap_or_default()
        .to_string()
}
