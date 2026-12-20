//! The app's tools on a person's own server and a cloud machine: the binary serves them. A client Gateway relays hands
//! the host MCP servers and answers its agents' tool calls on a cloud machine only.

mod common;

use std::process::Stdio;
use std::sync::Arc;

use common::start;
use futures::{SinkExt, StreamExt};
use nexus_host::server::{PROTOCOL, Peer, RELAYED_APP_REPLY, RELAYED_MCP_SERVERS, relayed_refusal, serve_socket};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message;

/// `nexus-host <args>` with none of a run's variables: its exit code and what it said.
fn run(args: &[&str]) -> (Option<i32>, String) {
    let output = nexus_workbench::process::command(env!("CARGO_BIN_EXE_nexus-host"))
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("{e}"));
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn the_binary_serves_the_apps_tools_and_needs_a_runs_variables() {
    let (code, said) = run(&["--mcp"]);
    assert_eq!(code, Some(1));
    assert!(said.contains("NEXUS_MCP_URL"), "{said}");
    // The browser's server and the launcher refuse to start without their credential too, instead of the usage.
    let (code, said) = run(&["--browser-mcp"]);
    assert_eq!(code, Some(1));
    assert!(!said.contains("Usage"), "{said}");
    let (code, said) = run(&["--mcp-launch=db"]);
    assert_eq!(code, Some(1));
    assert!(said.contains("--mcp-launch db"), "{said}");
    // Anything else is still the host's own command line.
    let (code, said) = run(&["--nonsense"]);
    assert_eq!(code, Some(1));
    assert!(said.contains("Usage"), "{said}");
}

/// Claude Code starts the server through the launcher with its whole environment. The server gets its own values and
/// the person's variables, and none of the credentials Claude Code holds.
#[cfg(unix)]
#[test]
fn the_launcher_starts_claudes_server_without_credentials() {
    use nexus_host::app_relay::{AppRelay, AppTools, Current};
    use nexus_host::server::Hub;
    use nexus_workbench::event::SessionAgent;
    use nexus_workbench::mcp_servers::{APP_ADDRESS_VAR, APP_TOKEN_VAR, Handed};

    let root = common::root("launcher");
    let script = root.join("db-mcp");
    nexus_workbench::process::write_fake_script(&script, "#!/bin/sh\nenv\n");

    let sign_in = nexus_workbench::session_choice::sign_in_identity("nx_tok");
    let current: Current = Arc::new(move || ("gw|acme".to_string(), sign_in.clone()));
    let relay = AppRelay::bind(Hub::new(), current).expect("bind");
    let tools = AppTools::new(env!("CARGO_BIN_EXE_nexus-host").into(), relay.clone());
    let handed: Handed = serde_json::from_value(json!({
        "servers": [{"name": "db", "command": script.to_string_lossy(), "secrets": ["DB_TOKEN"]}],
        "values": {"db": {"DB_TOKEN": "db-own"}},
    }))
    .expect("handed");
    tools.set_servers(handed);
    let launched = tools.launch(
        SessionAgent::Claude,
        "t1",
        "gw|acme",
        "ns_1",
        "https://gw",
        "nx_tok",
        None,
        Default::default(),
        &[],
    );
    let value = |name: &str| {
        launched
            .env
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
            .unwrap_or_else(|| panic!("no {name} in {:?}", launched.env))
    };

    let output = nexus_workbench::process::command(env!("CARGO_BIN_EXE_nexus-host"))
        .arg("--mcp-launch=db")
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env(APP_ADDRESS_VAR, value(APP_ADDRESS_VAR))
        .env(APP_TOKEN_VAR, value(APP_TOKEN_VAR))
        .env("ANTHROPIC_AUTH_TOKEN", "dummy")
        .env("ANTHROPIC_API_KEY", "dummy")
        .env("NEXUS_MCP_TOKEN", "dummy")
        .env("OTEL_EXPORTER_OTLP_LOGS_HEADERS", "dummy")
        .env("CLAUDE_CODE_MESSAGING_TOKEN", "dummy")
        .env("PERSON_OWN", "kept")
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("{e}"));
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{:?}: {stderr}", output.status);
    let lines: Vec<&str> = said.lines().collect();
    assert!(lines.contains(&"DB_TOKEN=db-own"), "{said}\n{stderr}");
    assert!(lines.contains(&"PERSON_OWN=kept"), "{said}\n{stderr}");
    let names: Vec<&str> = lines.iter().filter_map(|line| line.split('=').next()).collect();
    for credential in [
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_API_KEY",
        "NEXUS_MCP_TOKEN",
        "OTEL_EXPORTER_OTLP_LOGS_HEADERS",
        "CLAUDE_CODE_MESSAGING_TOKEN",
        APP_TOKEN_VAR,
    ] {
        assert!(!names.contains(&credential), "{credential} reached the server: {said}");
    }
}

#[cfg(unix)]
#[test]
fn opencode_launcher_keeps_the_fence_on_builtin_nexus_only() {
    use nexus_client::fence::{SESSION_VAR, TOKEN_VAR};
    use nexus_host::app_relay::{AppRelay, AppTools, Current};
    use nexus_host::server::Hub;
    use nexus_workbench::event::SessionAgent;
    use nexus_workbench::mcp_servers::{APP_ADDRESS_VAR, APP_TOKEN_VAR, Handed, REPLY_WAIT};

    let root = common::root("opencode-launcher");
    let script = root.join("db-mcp");
    nexus_workbench::process::write_fake_script(&script, "#!/bin/sh\nenv\n");
    let program = env!("CARGO_BIN_EXE_nexus-host");
    let sign_in = nexus_workbench::session_choice::sign_in_identity("nx_tok");
    let current: Current = Arc::new(move || ("gw|acme".to_string(), sign_in.clone()));
    let relay = AppRelay::bind(Hub::new(), current).expect("bind");
    let tools = AppTools::new(program.into(), relay.clone());
    let handed: Handed = serde_json::from_value(json!({
        "servers": [{"name": "db", "command": script, "secrets": ["DB_TOKEN"]}],
        "values": {"db": {"DB_TOKEN": "db-own"}},
    }))
    .expect("handed");
    tools.set_servers(handed);
    let fence = [
        (SESSION_VAR.into(), "cs_builtin".into()),
        (TOKEN_VAR.into(), "7".into()),
    ];
    let launched = tools.launch(
        SessionAgent::Opencode,
        "t1",
        "gw|acme",
        "ns_1",
        "https://gw",
        "nx_tok",
        None,
        Default::default(),
        &fence,
    );
    assert!(launched.session.app_servers.nexus && launched.session.app_servers.browser);
    let db = launched
        .session
        .servers
        .iter()
        .find(|server| server["name"] == "db")
        .expect("the Settings server");
    let value = |name: &str| {
        db["env"]
            .as_array()
            .expect("ACP environment")
            .iter()
            .find(|variable| variable["name"] == name)
            .and_then(|variable| variable["value"].as_str())
            .expect("launcher variable")
    };
    assert!(
        launched
            .session
            .servers
            .iter()
            .all(|server| server["env"].as_array().is_some_and(|env| env
                .iter()
                .all(|variable| variable["name"] != SESSION_VAR && variable["name"] != TOKEN_VAR)))
    );
    let request = nexus_workbench::mcp_launch::request(value(APP_TOKEN_VAR), "nexus");
    let answer = nexus_workbench::app_socket::relay(&relay.address(), &request, REPLY_WAIT).expect("launch reply");
    let builtin = nexus_workbench::mcp_launch::answer(&answer).expect("built-in server");
    for (key, value) in &fence {
        assert_eq!(builtin.env.get(key), Some(value));
    }
    assert_eq!(
        builtin.inherited,
        nexus_workbench::mcp_servers::InheritedEnv::NoCredentialsOrFence
    );

    let opencode_key = nexus_client::local_agents::agents::OPENCODE_KEY_ENV;
    let output = nexus_workbench::process::command(program)
        .arg("--mcp-launch=db")
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env(APP_ADDRESS_VAR, value(APP_ADDRESS_VAR))
        .env(APP_TOKEN_VAR, value(APP_TOKEN_VAR))
        .env(opencode_key, "dummy")
        .env("NEXUS_API_KEY", "dummy")
        .env(SESSION_VAR, "cs_inherited")
        .env(TOKEN_VAR, "3")
        .env("PERSON_OWN", "kept")
        .stdin(Stdio::null())
        .output()
        .expect("run the launcher");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(said.lines().any(|line| line == "DB_TOKEN=db-own"));
    assert!(said.lines().any(|line| line == "PERSON_OWN=kept"));
    for credential in [opencode_key, "NEXUS_API_KEY", SESSION_VAR, TOKEN_VAR, APP_TOKEN_VAR] {
        assert!(
            !said
                .lines()
                .any(|line| line.split_once('=').is_some_and(|(key, _)| key == credential)),
            "{credential} reached the server"
        );
    }
}

#[test]
fn only_a_client_gateway_relays_is_refused_the_apps_hand_offs() {
    for (call, refusal) in [
        (nexus_workbench::mcp_servers::SERVICE_CALL, RELAYED_MCP_SERVERS),
        (nexus_workbench::app_socket::REPLY_CALL, RELAYED_APP_REPLY),
    ] {
        assert_eq!(relayed_refusal(true, false, call), Some(refusal));
        assert_eq!(relayed_refusal(false, false, call), None);
        assert_eq!(relayed_refusal(false, true, call), None);
    }
    assert_eq!(relayed_refusal(true, false, "wb_overview"), None);
    // A cloud machine's owner answers its agents' tool calls and hands Settings' MCP servers through Gateway's relay.
    for call in [
        nexus_workbench::app_socket::REPLY_CALL,
        nexus_workbench::mcp_servers::SERVICE_CALL,
    ] {
        assert_eq!(relayed_refusal(true, true, call), None);
    }
}

/// On a cloud machine (`cloud.json`), the app Gateway relays hands the host Settings' MCP servers: the agents started
/// from then on get them.
#[tokio::test]
async fn a_relayed_app_hands_a_cloud_machine_its_mcp_servers() {
    use nexus_host::app_relay::{AppRelay, AppTools, Current};
    use nexus_host::gateway::HeadlessHost;
    use nexus_host::server::Server;
    use nexus_workbench::event::SessionAgent;

    let running = start("apptools-cloud-mcp");
    std::fs::write(running.root.join("cloud.json"), br#"{"machineId":"cm_test"}"#).expect("cloud.json");
    let host = Arc::new(HeadlessHost::new(
        None,
        running.root.clone(),
        running.hub.clone(),
        nexus_workbench::process::Shell::sh(),
        true,
        nexus_workbench::provider::LocalProvidersOptIn::Disabled,
    ));
    let current: Current = Arc::new(|| ("gw|acme".to_string(), "me".to_string()));
    let relay = AppRelay::bind(running.hub.clone(), current).expect("bind");
    host.set_app_tools(AppTools::new(env!("CARGO_BIN_EXE_nexus-host").into(), relay));
    let server = Arc::new(Server {
        api: running.api.clone(),
        hub: running.hub.clone(),
        token: common::TOKEN.into(),
        info: running.server.info.clone(),
        local: None,
        provision: Some(nexus_host::provision::Places::with_vars(
            running.root.clone(),
            running.root.join("home"),
            |_| None,
        )),
        shells: None,
        runners: None,
        tools_host: Some(host.clone()),
    });

    let (app, side) = tokio::io::duplex(64 * 1024);
    let (_stop, stopped) = watch::channel(false);
    nexus_task::spawn(async move {
        let ws = tokio_tungstenite::accept_async(side)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        serve_socket(ws, server, stopped, Peer::Relayed).await;
    });
    let (mut ws, _) = tokio_tungstenite::client_async("ws://relayed/", app)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let hello = json!({ "hello": { "token": "", "protocol": PROTOCOL } });
    ws.send(Message::Text(hello.to_string().into()))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let handed = json!({"servers": [{"name": "db", "command": "db-mcp", "secrets": ["DB_TOKEN"]}],
                        "values": {"db": {"DB_TOKEN": "db-own"}}});
    while let Some(Ok(message)) = ws.next().await {
        let Message::Text(text) = message else { continue };
        let value: Value = serde_json::from_str(text.as_str()).unwrap_or_else(|e| panic!("{e}"));
        if value.get("hello").is_some() {
            let request = json!({ "id": 3, "call": nexus_workbench::mcp_servers::SERVICE_CALL, "args": handed });
            ws.send(Message::Text(request.to_string().into()))
                .await
                .unwrap_or_else(|e| panic!("{e}"));
            continue;
        }
        if value["id"] == 3 {
            assert!(value.get("error").is_none(), "{value}");
            break;
        }
    }
    let launched = host.app_tools().expect("app tools").launch(
        SessionAgent::Claude,
        "t1",
        "gw|acme",
        "ns_1",
        "https://gw",
        "nx_tok",
        None,
        Default::default(),
        &[],
    );
    assert!(launched.names.contains(&"db".to_string()), "{:?}", launched.names);
}

/// On a cloud machine (`cloud.json`), the app Gateway relays gets the agent's tool call and its answer reaches the
/// agent: the same path as a person's own server over SSH.
#[tokio::test]
async fn a_relayed_app_answers_a_cloud_machines_tool_call() {
    use nexus_host::app_relay::{AppRelay, AppTools, Current};
    use nexus_host::gateway::HeadlessHost;
    use nexus_host::server::Server;
    use nexus_workbench::mcp_servers::{PULL_REQUEST_TOOLS, REPLY_WAIT};

    let running = start("apptools-cloud");
    std::fs::write(running.root.join("cloud.json"), br#"{"machineId":"cm_test"}"#).expect("cloud.json");
    let host = Arc::new(HeadlessHost::new(
        None,
        running.root.clone(),
        running.hub.clone(),
        nexus_workbench::process::Shell::sh(),
        true,
        nexus_workbench::provider::LocalProvidersOptIn::Disabled,
    ));
    let current: Current = Arc::new(|| ("gw|acme".to_string(), "me".to_string()));
    let relay = AppRelay::bind(running.hub.clone(), current).expect("bind");
    host.set_app_tools(AppTools::new(env!("CARGO_BIN_EXE_nexus-host").into(), relay.clone()));
    let credential = relay.grant("t1", "gw|acme", "ns_1", "me");
    let server = Arc::new(Server {
        api: running.api.clone(),
        hub: running.hub.clone(),
        token: common::TOKEN.into(),
        info: running.server.info.clone(),
        local: None,
        provision: Some(nexus_host::provision::Places::with_vars(
            running.root.clone(),
            running.root.join("home"),
            |_| None,
        )),
        shells: None,
        runners: None,
        tools_host: Some(host),
    });

    let (app, side) = tokio::io::duplex(64 * 1024);
    let (_stop, stopped) = watch::channel(false);
    nexus_task::spawn(async move {
        let ws = tokio_tungstenite::accept_async(side)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        serve_socket(ws, server, stopped, Peer::Relayed).await;
    });
    let (mut ws, _) = tokio_tungstenite::client_async("ws://relayed/", app)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let hello = json!({ "hello": { "token": "", "protocol": PROTOCOL } });
    ws.send(Message::Text(hello.to_string().into()))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let mut agent = None;
    let answer = json!({"jsonrpc": "2.0", "id": 5, "result": {"content": [], "isError": false}});
    while let Some(Ok(message)) = ws.next().await {
        let Message::Text(text) = message else { continue };
        let value: Value = serde_json::from_str(text.as_str()).unwrap_or_else(|e| panic!("{e}"));
        if value.get("hello").is_some() {
            // The agent's call on the host's socket, once the app is connected.
            let (address, token) = (relay.address(), credential.clone());
            agent = Some(std::thread::spawn(move || {
                let request = json!({"token": token, "tools": PULL_REQUEST_TOOLS,
                    "message": {"jsonrpc": "2.0", "id": 5}});
                nexus_workbench::app_socket::relay(&address, &request, REPLY_WAIT).expect("the host's reply")
            }));
            continue;
        }
        if value["event"] == nexus_workbench::app_socket::CALL_EVENT {
            assert_eq!(value["payload"]["thread"], "t1", "{value}");
            let reply = json!({ "id": 9, "call": nexus_workbench::app_socket::REPLY_CALL,
                "args": {"id": value["payload"]["id"], "reply": answer} });
            ws.send(Message::Text(reply.to_string().into()))
                .await
                .unwrap_or_else(|e| panic!("{e}"));
            continue;
        }
        if value["id"] == 9 {
            assert!(value.get("error").is_none(), "{value}");
            break;
        }
    }
    let said = agent.expect("the agent called").join().expect("the agent's thread");
    let said: Value = serde_json::from_str(said.trim()).expect("JSON");
    assert_eq!(said, answer);
}

#[tokio::test]
async fn a_relayed_client_cannot_hand_mcp_servers_or_answer_tool_calls() {
    let running = start("apptools-relay");
    let (app, host) = tokio::io::duplex(64 * 1024);
    let (_stop, stopped) = watch::channel(false);
    let server = Arc::clone(&running.server);
    nexus_task::spawn(async move {
        let ws = tokio_tungstenite::accept_async(host)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        serve_socket(ws, server, stopped, Peer::Relayed).await;
    });
    let (mut ws, _) = tokio_tungstenite::client_async("ws://relayed/", app)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let hello = json!({ "hello": { "token": "", "protocol": PROTOCOL } });
    ws.send(Message::Text(hello.to_string().into()))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let calls = [
        (1, nexus_workbench::mcp_servers::SERVICE_CALL, RELAYED_MCP_SERVERS),
        (2, nexus_workbench::app_socket::REPLY_CALL, RELAYED_APP_REPLY),
    ];
    let mut answered = 0;
    while let Some(Ok(message)) = ws.next().await {
        let Message::Text(text) = message else { continue };
        let value: Value = serde_json::from_str(text.as_str()).unwrap_or_else(|e| panic!("{e}"));
        if value.get("hello").is_some() {
            for (id, call, _) in calls {
                let request = json!({ "id": id, "call": call, "args": {"id": 1, "reply": {}} });
                ws.send(Message::Text(request.to_string().into()))
                    .await
                    .unwrap_or_else(|e| panic!("{e}"));
            }
            continue;
        }
        let Some(id) = value.get("id").and_then(Value::as_u64) else {
            continue;
        };
        let (_, _, refusal) = calls.iter().find(|(at, _, _)| *at == id).expect("one of ours");
        assert_eq!(value.get("error").and_then(Value::as_str), Some(*refusal), "{value}");
        answered += 1;
        if answered == calls.len() {
            return;
        }
    }
    panic!("not every hand-off was answered");
}

/// On a cloud machine, the changes its agents made while no app was connected go to the app Gateway relays, oldest
/// first, and only to it. A fresh copy of the notes keeps showing the ones that still wait.
#[tokio::test]
async fn only_a_relayed_app_takes_a_cloud_machines_kept_note_changes() {
    use nexus_host::app_relay::{AppRelay, AppTools, Current};
    use nexus_host::gateway::HeadlessHost;
    use nexus_host::memory_queue::MemoryQueue;
    use nexus_host::server::Server;
    use nexus_workbench::api::{Answer, Request};
    use nexus_workbench::provision::{MEMORY_CALL, MEMORY_CHANGES_CALL};

    let running = start("apptools-kept-notes");
    std::fs::write(running.root.join("cloud.json"), br#"{"machineId":"cm_test"}"#).expect("cloud.json");
    let host = Arc::new(HeadlessHost::new(
        None,
        running.root.clone(),
        running.hub.clone(),
        nexus_workbench::process::Shell::sh(),
        true,
        nexus_workbench::provider::LocalProvidersOptIn::Disabled,
    ));
    let current: Current = Arc::new(|| ("gw|acme".to_string(), "me".to_string()));
    // A hub of its own: no app is connected to it.
    let relay = AppRelay::bind(nexus_host::server::Hub::new(), current).expect("bind");
    relay.keep_memory(Arc::new(MemoryQueue::new(
        running.root.join("memory-queue.json"),
        running.root.join(nexus_host::files::MEMORY_COPY),
        Arc::new(|_: &str| None),
    )));
    host.set_app_tools(AppTools::new(env!("CARGO_BIN_EXE_nexus-host").into(), relay.clone()));
    let server = Server {
        api: running.api.clone(),
        hub: running.hub.clone(),
        token: common::TOKEN.into(),
        info: running.server.info.clone(),
        local: None,
        provision: Some(nexus_host::provision::Places::with_vars(
            running.root.clone(),
            running.root.join("home"),
            |_| None,
        )),
        shells: None,
        runners: None,
        tools_host: Some(host),
    };
    let token = relay.grant("t1", "gw|acme", "ns_1", "me");
    for text in ["first", "second"] {
        let (address, token) = (relay.address(), token.clone());
        let kept = nexus_task::spawn_blocking(move || {
            nexus_workbench::memory::relay_write(&address, &token, "remember", &json!({ "text": text }))
        });
        let kept = kept.await.expect("answered");
        assert_ne!(kept["isError"], true, "{kept}");
    }

    let ask = async |call: &str, args: Value, peer: Peer| {
        let request = Request {
            id: 1,
            call: call.into(),
            args,
        };
        match server.answer(request, peer).await.answer {
            Answer::Ok(value) => Ok(value),
            Answer::Error(error) => Err(error),
        }
    };
    assert!(
        ask(MEMORY_CHANGES_CALL, json!({}), Peer::Local).await.is_err(),
        "a process on the machine takes nothing"
    );
    let first = ask(MEMORY_CHANGES_CALL, json!({ "done": null }), Peer::Relayed)
        .await
        .expect("the oldest");
    assert_eq!(first["scope"], "gw|acme");
    assert_eq!(first["next"]["change"]["text"], "first");
    // Asked again without an answer to it, the same change comes.
    let again = ask(MEMORY_CHANGES_CALL, json!({}), Peer::Relayed).await;
    assert_eq!(again.as_ref(), Ok(&first));
    let done = json!({ "done": first["next"]["id"] });
    let second = ask(MEMORY_CHANGES_CALL, done, Peer::Relayed).await.expect("the next");
    assert_eq!(second["next"]["change"]["text"], "second");

    // An app that takes no more sends its copy: what still waits stays readable.
    ask(MEMORY_CALL, json!({ "notes": [] }), Peer::Relayed)
        .await
        .expect("the copy");
    let copy = nexus_agent_memory::Store::new(running.root.join(nexus_host::files::MEMORY_COPY));
    let notes = copy.all_entries().expect("read").entries;
    assert_eq!(
        notes.iter().map(|note| note.text.as_str()).collect::<Vec<_>>(),
        ["second"]
    );
    let done = json!({ "done": second["next"]["id"] });
    let none = ask(MEMORY_CHANGES_CALL, done, Peer::Relayed).await.expect("none");
    assert_eq!(none["next"], Value::Null);
}
