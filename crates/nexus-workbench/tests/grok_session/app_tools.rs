use super::*;
use nexus_workbench::orchestra::tools;
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn setup_app(name: &str) -> Setup {
    let s = setup_with(name, Default::default(), true, |mut config| {
        config.terminal = true;
        config
    });
    s.host
        .extra
        .lock()
        .expect("fixture environment")
        .insert("FAKE_GROK_APP_TOOLS".into(), "1".into());
    s
}

fn app_result(s: &Setup, call: usize) -> Value {
    let log = std::fs::read_to_string(s.host.memory.join("app-call")).expect("MCP result log");
    serde_json::from_str(log.lines().nth(call).expect("recorded MCP result")).expect("MCP result")
}

async fn approve_call(s: &Setup, id: &str, call: usize) {
    let events = wait_for(&s.workbench, id, |events| {
        events
            .iter()
            .filter(|event| matches!(event.event, WbEvent::Approval { .. }))
            .count()
            > call
    })
    .await;
    let request = events
        .iter()
        .rev()
        .find_map(|event| match &event.event {
            WbEvent::Approval { request_id, .. } => Some(request_id),
            _ => None,
        })
        .expect("Grok's approval request");
    let calls = std::fs::read_to_string(s.host.memory.join("app-call")).unwrap_or_default();
    assert_eq!(
        calls.lines().count(),
        call,
        "the server received no call before approval"
    );
    s.workbench
        .approve(id, request, Decision::Allow, None, None, None)
        .expect("person approves once");
}

#[tokio::test]
async fn grok_discovers_app_tools_in_each_mode_and_uses_native_approval() {
    for (name, mode) in [
        ("ask", PermissionMode::Default),
        ("plan", PermissionMode::Plan),
        ("auto", PermissionMode::Auto),
    ] {
        let s = setup_app(&format!("grok-app-{name}"));
        let session = s
            .workbench
            .create_thread(NewThread {
                orchestration: true,
                ..grok(&s, mode, "app:terminal_list {}")
            })
            .await
            .expect("Grok session");
        if mode != PermissionMode::Auto {
            approve_call(&s, &session.id, 0).await;
        }

        let events = wait_for(&s.workbench, &session.id, |events| turn_ends(events).len() == 1).await;
        assert_eq!(turn_ends(&events), [TurnStatus::Completed]);
        assert_eq!(app_result(&s, 0)["isError"], false);
        assert_eq!(
            events
                .iter()
                .any(|entry| matches!(entry.event, WbEvent::Approval { .. })),
            mode != PermissionMode::Auto
        );
        assert!(!events.iter().any(|entry| matches!(&entry.event,
            WbEvent::Notice { text, .. } if text.contains("has not connected to Nexus's app tools"))));

        let tools = std::fs::read_to_string(s.host.memory.join("app-tools")).expect("authenticated tool discovery");
        let listed: Value = serde_json::from_str(tools.trim()).expect("MCP tool list");
        let names: BTreeSet<_> = listed["tools"]
            .as_array()
            .expect("listed tools")
            .iter()
            .map(|tool| tool["name"].as_str().expect("tool name"))
            .collect();
        let expected: BTreeSet<_> = tools::NAMES
            .into_iter()
            .chain([
                "terminal_open",
                "terminal_run",
                "terminal_read",
                "terminal_input",
                "terminal_request_user",
                "terminal_list",
                "terminal_interrupt",
                "terminal_stop",
                // The app actions: Grok's own mode decides whether it asks, as for the other app tools.
                "find_app_action",
                "do_app_action",
            ])
            .collect();
        assert_eq!(names, expected, "{mode:?}");
        s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(s.root);
    }
}

#[tokio::test]
async fn plan_refuses_app_mutations_even_after_grok_gets_an_approval() {
    let s = setup_app("grok-app-plan-mutations");
    let session = root(
        &s,
        NewThread {
            orchestration: true,
            ..grok(&s, PermissionMode::Plan, "hello")
        },
    )
    .await;
    for (i, (prompt, reason)) in [
        (
            r#"app:schedule_session {"prompt":"Review","every_minutes":10}"#,
            "schedule sessions",
        ),
        (r#"app:archive_session {}"#, "archive sessions"),
        (r#"app:stop_session {"session_id":"fixture-child"}"#, "stop subsessions"),
        (
            r#"app:terminal_run {"command":"printf probe","request_id":"plan-probe"}"#,
            "terminal_plan_mode",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        s.workbench
            .send(&session.id, prompt)
            .await
            .expect("send app tool prompt");
        approve_call(&s, &session.id, i).await;
        wait_for(&s.workbench, &session.id, |events| turn_ends(events).len() == i + 2).await;
        let result = app_result(&s, i);
        assert_eq!(result["isError"], true, "{prompt}");
        let body = result["content"][0]["text"].as_str().expect("tool failure details");
        assert!(body.contains(reason), "{body}");
        if i != 3 {
            assert_eq!(
                serde_json::from_str::<Value>(body).expect("orchestration refusal")["code"],
                "plan_mode"
            );
        }
    }
    assert!(s.workbench.schedules().expect("schedules").is_empty());
    assert!(!thread(&s.workbench, &session.id).archived);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn grok_native_commands_are_recorded_as_its_own_shell_with_app_tools() {
    let s = setup_app("grok-native-shell");
    let session = s
        .workbench
        .create_thread(NewThread {
            orchestration: true,
            ..grok(&s, PermissionMode::Default, "run ls")
        })
        .await
        .expect("Grok session");
    approve_call(&s, &session.id, 0).await;
    wait_for(&s.workbench, &session.id, |events| turn_ends(events).len() == 1).await;
    let history = s
        .workbench
        .terminal(&session.id, "list", json!({}), true)
        .await
        .expect("terminal history");
    assert_eq!(history[0]["bypassCode"], "agent_own_shell");
    assert_eq!(history[0]["route"], "externalObserved");
    assert_eq!(history[0]["status"], "completed");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}
