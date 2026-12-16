//! Antigravity app tools through the Workbench's ACP launch and authenticated MCP server.

mod support;

use std::path::Path;
use std::sync::atomic::Ordering;

use nexus_workbench::NewThread;
use nexus_workbench::event::{Decision, PermissionMode, SessionAgent, Via, WbEvent};
use serde_json::{Value, json};
use support::*;

fn setup_agy(name: &str, version: &str, connect: bool) -> Setup {
    let s = setup_with(name, Default::default(), true, |mut config| {
        config.terminal = true;
        config.subsession_agents = nexus_workbench::SubsessionAgents::all();
        config
    });
    // Each stand-in build needs its own path because the initialize result is cached by binary.
    let binary = Path::new(env!("CARGO_BIN_EXE_fake-agy"));
    let fake = s.root.join(binary.file_name().expect("fixture executable name"));
    std::fs::hard_link(binary, &fake)
        .or_else(|_| std::fs::copy(binary, &fake).map(|_| ()))
        .expect("separate fixture executable");
    *s.host.antigravity_program.lock().expect("fixture program") = Some(fake);
    {
        let mut env = s.host.extra.lock().expect("fixture environment");
        env.insert("FAKE_AGY_VERSION".into(), version.into());
        if connect {
            env.insert("FAKE_AGY_APP_TOOLS".into(), "1".into());
        }
    }
    s
}

async fn start_agy(s: &Setup, mode: PermissionMode, prompt: &str) -> String {
    s.workbench
        .create_thread(NewThread {
            agent: SessionAgent::Antigravity,
            via: Via::Subscription,
            permission_mode: mode,
            orchestration: true,
            ..new_root(&s.project, prompt)
        })
        .await
        .expect("Antigravity session")
        .id
}

fn recorded(s: &Setup, file: &str) -> Value {
    let records = std::fs::read_to_string(s.host.memory.join(file)).expect("fixture record");
    serde_json::from_str(records.lines().last().expect("last fixture record")).expect("JSON record")
}

fn set_env(s: &Setup, name: &str, value: &str) {
    s.host
        .extra
        .lock()
        .expect("fixture environment")
        .insert(name.into(), value.into());
}

fn assert_no_terminal_tools(listed: &Value) {
    for tool in listed["tools"].as_array().expect("authenticated tool list") {
        let name = tool["name"].as_str().expect("tool name");
        assert!(!name.starts_with("terminal_"), "unexpected tool: {name}");
    }
}

fn has_tool(listed: &Value, name: &str) -> bool {
    listed["tools"]
        .as_array()
        .expect("authenticated tool list")
        .iter()
        .any(|tool| tool["name"] == name)
}

#[tokio::test]
async fn antigravity_lists_its_toolsets_and_keeps_its_native_shell() {
    for (name, mode, switch, crew) in [
        ("agy-app-open", PermissionMode::Default, false, true),
        ("agy-app-sandbox", PermissionMode::Default, true, false),
        ("agy-app-auto-first", PermissionMode::Auto, false, false),
    ] {
        let s = setup_agy(name, "1.5.24", true);
        s.host.antigravity_sandbox.store(switch, Ordering::SeqCst);
        let id = start_agy(&s, mode, "run ls").await;
        let ask = approval(&s.workbench, &id).await;
        s.workbench
            .approve(&id, &ask, Decision::Allow, None, None, None)
            .expect("person approves the native command");
        let events = wait_for(&s.workbench, &id, |events| turn_ends(events).len() == 1).await;
        if crew {
            assert_eq!(recorded(&s, "mcp_servers"), json!([{"name":"nexus_app","type":"http"}]));
            let listed = recorded(&s, "app-tools");
            assert_no_terminal_tools(&listed);
            for name in ["start_session", "message_session", "wait_sessions", "subscribe_session"] {
                assert!(has_tool(&listed, name), "{name}");
            }
        } else {
            assert_eq!(recorded(&s, "mcp_servers"), json!([]));
            assert!(!s.host.memory.join("app-tools").exists());
        }
        let meta = recorded(&s, "session-meta");
        let guidance = meta["antigravity"]["systemPrompt"]["append"]
            .as_str()
            .expect("Antigravity guidance");
        assert!(guidance.contains("viewer link"));
        assert_eq!(guidance.contains("Call list_projects"), crew);
        assert_eq!(guidance.contains("It cannot start or manage subsessions."), !crew);
        assert_eq!(guidance.contains("Use start_session for coordinated work"), crew);
        assert!(guidance.contains("run_command"));
        assert!(!guidance.contains("terminal_"));

        let history = s
            .workbench
            .terminal(&id, "list", json!({}), true)
            .await
            .expect("terminal history");
        assert_eq!(history[0]["command"], "ls");
        assert_eq!(history[0]["bypassCode"], "agent_own_shell");
        assert_eq!(
            history[0]["bypassReason"],
            "Antigravity ran this command in its own shell."
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(&event.event, WbEvent::Notice { text } if
                    text.contains("has not connected") || text.starts_with(nexus_workbench::terminal::BYPASS_NOTICE)
                ))
        );
        s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(s.root);
    }
}

#[tokio::test]
async fn antigravity_notices_distinguish_an_old_build_from_a_missing_connection() {
    for (version, expected, servers) in [
        ("1.5.23", "subsession tools. Update Antigravity to use them.", json!([])),
        (
            "1.5.24",
            "has not connected to Nexus's app tools. Antigravity can still run commands in its own shell.",
            json!([{"name":"nexus_app","type":"http"}]),
        ),
    ] {
        let s = setup_agy(&format!("agy-app-notice-{version}"), version, false);
        let id = start_agy(&s, PermissionMode::Default, "hello").await;
        let events = answered(&s.workbench, &id, "hello").await;
        assert_eq!(recorded(&s, "mcp_servers"), servers);
        assert!(
            events
                .iter()
                .any(|event| matches!(&event.event, WbEvent::Notice { text } if text.contains(expected)))
        );
        assert!(
            !events.iter().any(
                |event| matches!(&event.event, WbEvent::Notice { text } if text.contains("disabled for this run"))
            )
        );
        s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(s.root);
    }
}

#[tokio::test]
async fn antigravity_passes_its_app_tool_approval_to_the_person() {
    let s = setup_agy("agy-app-approval", "1.5.29", true);
    let id = start_agy(&s, PermissionMode::Default, "list projects").await;
    let ask = approval(&s.workbench, &id).await;
    assert!(!s.host.memory.join("app-call").exists());

    s.workbench
        .approve(&id, &ask, Decision::Allow, None, None, None)
        .expect("person approves the MCP call");
    let events = wait_for(&s.workbench, &id, |events| turn_ends(events).len() == 1).await;
    assert_eq!(turn_ends(&events), [nexus_workbench::event::TurnStatus::Completed]);
    assert!(events.iter().any(|event| matches!(
        &event.event,
        WbEvent::Approval { tool, input, .. } if tool == "mcp__nexus_app__list_projects" && input == &json!({})
    )));
    assert_eq!(recorded(&s, "app-call")["isError"], false);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn antigravity_launches_offer_subsessions_without_terminal_tools() {
    use futures::stream::{self, StreamExt};

    let cases: Vec<_> = [
        PermissionMode::Default,
        PermissionMode::AcceptEdits,
        PermissionMode::Plan,
        PermissionMode::Auto,
        PermissionMode::BypassPermissions,
    ]
    .into_iter()
    .flat_map(|mode| {
        [false, true]
            .into_iter()
            .flat_map(move |switch| [None, Some(false), Some(true)].map(move |auto| (mode, switch, auto)))
    })
    .collect();
    stream::iter(cases)
        .for_each_concurrent(4, |(mode, switch, auto)| async move {
            let s = setup_agy(&format!("agy-arm-{mode:?}-{switch}-{auto:?}"), "1.5.24", true);
            s.host.antigravity_sandbox.store(switch, Ordering::SeqCst);
            if auto == Some(false) {
                set_env(&s, "FAKE_AGY_NO_AUTO", "1");
            }
            if auto.is_some() {
                let primer = start_agy(&s, PermissionMode::Auto, "learn Auto").await;
                answered(&s.workbench, &primer, "learn Auto").await;
            }
            let parent = root(
                &s,
                NewThread {
                    permission_mode: PermissionMode::BypassPermissions,
                    ..new_root(&s.project, "Review sessions")
                },
            )
            .await;
            let subsession = s
                .workbench
                .start_child(
                    &parent.id,
                    nexus_workbench::StartChild {
                        permission_mode: Some(mode),
                        ..child(SessionAgent::Antigravity, "inspect tools")
                    },
                )
                .await
                .expect("start Antigravity subsession");
            wait_for(&s.workbench, &subsession.id, |events| turn_ends(events).len() == 1).await;
            let listed = recorded(&s, "app-tools");
            assert_no_terminal_tools(&listed);
            let sandboxed = switch || (mode == PermissionMode::Auto && auto != Some(true));
            for tool in nexus_agent_memory::tools::NAMES {
                assert!(!has_tool(&listed, tool), "{tool} {mode:?} {switch} {auto:?}");
            }
            assert!(has_tool(&listed, "report_to_parent"), "{mode:?} {switch} {auto:?}");
            if sandboxed {
                assert_eq!(listed["tools"].as_array().expect("tool list").len(), 1);
            }
            for tool in [
                "start_session",
                "message_session",
                "schedule_session",
                "handoff_session",
                "stop_session",
                "archive_session",
            ] {
                assert_eq!(has_tool(&listed, tool), !sandboxed, "{tool} {mode:?} {switch} {auto:?}");
            }
            s.workbench.shutdown().await;
            let _ = std::fs::remove_dir_all(s.root);
        })
        .await;
}

fn assert_crew_needs_restart(s: &Setup, id: &str, permission: Value) {
    let summary = thread(&s.workbench, id);
    let running = s.workbench.runs_as(&summary);
    assert_eq!(running["toolPermission"], permission);
    assert!(running.get("--sandbox").is_none(), "{running}");
    assert_eq!(running["Terminal tools"], "unavailable");
    assert_eq!(running["Subsession tools"], "unavailable until Antigravity restarts");
}

#[tokio::test]
async fn live_auto_switch_refuses_crew_until_the_corrected_launch() {
    let s = setup_agy("agy-switch-with-crew", "1.5.24", true);
    set_env(&s, "FAKE_AGY_NO_AUTO", "1");
    set_env(&s, "FAKE_AGY_TRY_CREW", "1");
    let id = start_agy(&s, PermissionMode::Default, "run ls").await;
    let ask = approval(&s.workbench, &id).await;
    assert!(has_tool(&recorded(&s, "app-tools"), "start_session"));
    s.workbench
        .update(&id, mode(PermissionMode::Auto))
        .expect("request Auto");
    until("the running session takes Auto", || {
        thread(&s.workbench, &id).permission_mode == PermissionMode::Auto
    })
    .await;
    assert_crew_needs_restart(&s, &id, json!("request-review"));
    s.workbench
        .approve(&id, &ask, Decision::Allow, None, None, None)
        .expect("approve native command");
    wait_for(&s.workbench, &id, |events| turn_ends(events).len() == 1).await;
    let terminal = recorded(&s, "terminal-attempt");
    assert_eq!(terminal["error"]["code"], -32602, "{terminal}");
    assert_eq!(terminal["error"]["message"], "Unknown tool: terminal_run");
    let crew = recorded(&s, "crew-attempt");
    assert_eq!(crew["isError"], true);
    assert!(crew.to_string().contains("restart_required"), "{crew}");
    assert!(s.workbench.list_children(&id).expect("subsessions").sessions.is_empty());
    s.workbench
        .send(&id, "corrected launch")
        .await
        .expect("restart for Auto fallback");
    answered(&s.workbench, &id, "corrected launch").await;
    let settings = s.workbench.runs_as(&thread(&s.workbench, &id));
    assert_eq!(settings["--sandbox"], "on");
    assert_eq!(settings["toolPermission"], "proceed-in-sandbox");
    assert_eq!(settings["Subsession tools"], "unavailable in the sandbox");
    assert_eq!(recorded(&s, "mcp_servers"), json!([]));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn stale_auto_support_revokes_crew_before_the_first_prompt() {
    for (name, switch) in [
        ("agy-stale-auto-omitted", "FAKE_AGY_NO_AUTO"),
        ("agy-stale-auto-refused", "FAKE_AGY_REFUSE_AUTO"),
    ] {
        let s = setup_agy(name, "1.5.24", true);
        let primer = start_agy(&s, PermissionMode::Auto, "learn Auto").await;
        answered(&s.workbench, &primer, "learn Auto").await;
        set_env(&s, switch, "1");
        set_env(&s, "FAKE_AGY_LIST_ON_PROMPT", "1");
        let id = start_agy(&s, PermissionMode::Auto, "run ls").await;
        let ask = approval(&s.workbench, &id).await;
        assert!(has_tool(&recorded(&s, "app-tools"), "start_session"));
        assert_no_terminal_tools(&recorded(&s, "prompt-tools"));
        assert!(!has_tool(&recorded(&s, "prompt-tools"), "start_session"));
        assert_crew_needs_restart(&s, &id, Value::Null);

        s.workbench
            .approve(&id, &ask, Decision::Allow, None, None, None)
            .expect("approve native command");
        wait_for(&s.workbench, &id, |events| turn_ends(events).len() == 1).await;
        s.workbench
            .send(&id, "corrected launch")
            .await
            .expect("restart with Auto fallback");
        answered(&s.workbench, &id, "corrected launch").await;
        assert_eq!(s.workbench.runs_as(&thread(&s.workbench, &id))["--sandbox"], "on");
        assert_eq!(recorded(&s, "mcp_servers"), json!([]));
        s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(s.root);
    }
}

#[tokio::test]
async fn missing_live_version_drops_the_app_grant() {
    let s = setup_agy("agy-missing-live-version", "1.5.24", false);
    set_env(&s, "FAKE_AGY_NO_LIVE_VERSION", "1");
    let id = start_agy(&s, PermissionMode::Default, "hello").await;
    let events = answered(&s.workbench, &id, "hello").await;
    assert_eq!(recorded(&s, "mcp_servers"), json!([]));
    let settings = s.workbench.runs_as(&thread(&s.workbench, &id));
    assert!(settings.get("nexus_app tools").is_none(), "{settings}");
    assert_eq!(settings["Terminal tools"], "unavailable");
    assert!(
        events
            .iter()
            .any(|event| matches!(&event.event, WbEvent::Notice { text } if text.contains("Update Antigravity")))
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}
