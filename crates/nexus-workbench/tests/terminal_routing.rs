//! Provider event reconciliation never starts or replays a command.
use crate::support;
use nexus_workbench::{
    Config,
    event::{Decision, PermissionMode, WbEvent},
};
use serde_json::json;
use support::*;

#[tokio::test]
async fn native_provider_calls_are_recorded_once_with_their_actual_ownership_and_no_invented_exit_code() {
    for terminal in [false, true] {
        let s = setup_with(&format!("native-history-{terminal}"), bounded(), false, |config| {
            Config { terminal, ..config }
        });
        let mut new = new_root(&s.project, "tool");
        new.permission_mode = PermissionMode::Default;
        new.orchestration = false;
        let created = s.workbench.create_thread(new).await.expect("session");
        let request = approval(&s.workbench, &created.id).await;
        let pending = s
            .workbench
            .terminal(&created.id, "list", json!({}), true)
            .await
            .expect("history while pending");
        assert_eq!(pending[0]["status"], "providerPending");
        assert_eq!(pending[0]["owner"], "provider");
        assert_eq!(pending[0]["route"], "externalObserved");
        assert!(
            s.workbench
                .terminal(&created.id, "execute", json!({"id": pending[0]["id"]}), true)
                .await
                .expect_err("no replay")
                .starts_with(if terminal {
                    "terminal_external_process"
                } else {
                    "terminal_unavailable"
                })
        );
        s.workbench
            .approve(&created.id, &request, Decision::Allow, None, None, None)
            .expect("provider approval");
        wait_for(&s.workbench, &created.id, |events| turn_ends(events).len() == 1).await;
        let history = s
            .workbench
            .terminal(&created.id, "list", json!({}), true)
            .await
            .expect("history");
        let rows = history.as_array().expect("entries");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["status"], "completed");
        assert!(
            rows[0]["exitCode"].is_null(),
            "a tool result is not a process exit code"
        );
        assert_eq!(
            rows[0]["bypassCode"],
            if terminal {
                "native_execution_unintercepted"
            } else {
                "host_unsupported"
            }
        );
        let notices = s
            .workbench
            .events(&created.id, 0)
            .expect("events")
            .into_iter()
            .filter(|event| matches!(&event.event, WbEvent::Notice { text, .. } if text.starts_with(nexus_workbench::terminal::BYPASS_NOTICE)))
            .count();
        assert_eq!(notices, 1);
        s.workbench
            .send(&created.id, "another tool")
            .await
            .expect("second provider call");
        let events = wait_for(&s.workbench, &created.id, |events| {
            events
                .iter()
                .filter(|event| matches!(event.event, WbEvent::Approval { .. }))
                .count()
                == 2
        })
        .await;
        let request = events
            .iter()
            .rev()
            .find_map(|event| match &event.event {
                WbEvent::Approval { request_id, .. } => Some(request_id.clone()),
                _ => None,
            })
            .expect("second approval");
        s.workbench
            .approve(&created.id, &request, Decision::Allow, None, None, None)
            .expect("approve second call");
        wait_for(&s.workbench, &created.id, |events| turn_ends(events).len() == 2).await;
        let history = s
            .workbench
            .terminal(&created.id, "list", json!({}), true)
            .await
            .expect("both receipts");
        let rows = history.as_array().expect("rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["command"], rows[1]["command"]);
        assert_ne!(rows[0]["id"], rows[1]["id"]);
        assert_ne!(rows[0]["providerCallId"], rows[1]["providerCallId"]);
        assert_eq!(rows[1]["status"], "completed");
        s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(s.root);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn shared_agent_shell_input_is_history_without_persisting_human_input() {
    let s = setup_with("shell-input-history", bounded(), false, |config| Config {
        terminal: true,
        ..config
    });
    let mut new = new_root(&s.project, "hello");
    new.permission_mode = PermissionMode::BypassPermissions;
    new.orchestration = false;
    let thread = root(&s, new).await;
    let shell = s
        .workbench
        .terminal(&thread.id, "open", json!({"request_id":"shell"}), false)
        .await
        .expect("open");
    s.workbench
        .terminal(
            &thread.id,
            "input",
            json!({"id":shell["id"], "data":"echo agent-command\n", "lease":shell["lease"]}),
            false,
        )
        .await
        .expect("agent input");
    s.workbench
        .terminal(&thread.id, "take", json!({"id":shell["id"]}), true)
        .await
        .expect("takeover");
    s.workbench
        .terminal(
            &thread.id,
            "input",
            json!({"id":shell["id"], "data":"echo human-only\n"}),
            true,
        )
        .await
        .expect("human input");
    let history = s
        .workbench
        .terminal(&thread.id, "submissions", json!({"id":shell["id"]}), true)
        .await
        .expect("input history");
    assert_eq!(history["inputs"], json!(["echo agent-command\n"]));
    s.workbench
        .terminal(&thread.id, "private", json!({"id":shell["id"]}), true)
        .await
        .expect("private");
    assert!(
        s.workbench
            .terminal(&thread.id, "submissions", json!({"id":shell["id"]}), false)
            .await
            .expect_err("private history")
            .starts_with("terminal_private")
    );
    s.workbench
        .terminal(
            &thread.id,
            "input",
            json!({"id":shell["id"], "data":"echo private-only\n"}),
            true,
        )
        .await
        .expect("private input");
    let db = rusqlite::Connection::open(s.root.join("workbench.sqlite3")).expect("database");
    let journal: String = db
        .query_row("select group_concat(body) from terminal_command_events", [], |row| {
            row.get(0)
        })
        .expect("events");
    assert!(journal.contains("agent-command"));
    assert!(!journal.contains("human-only"));
    assert!(!journal.contains("private-only"));
    s.workbench.shutdown().await;
}

fn default_terminal_thread(project: &str, text: &str) -> nexus_workbench::NewThread {
    let mut new = new_root(project, text);
    new.permission_mode = PermissionMode::Default;
    new
}

/// A call already allowed by Claude Code's classifier still needs Run in Nexus Default.
#[tokio::test]
async fn default_stages_a_terminal_call_already_classified_by_claude() {
    let s = support::watch::setup_terminal("default-classified");
    let id = root(&s, default_terminal_thread(&s.project, "terminal classified"))
        .await
        .id;
    let entries = s
        .workbench
        .terminal(&id, "list", json!({}), true)
        .await
        .expect("terminal history");
    assert_eq!(entries[0]["status"], "awaitingUser");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// In Nexus Auto, a call that Claude Code still asks about needs the person's one-time answer.
#[tokio::test]
async fn auto_shows_claudes_terminal_ask_without_permission_suggestions() {
    let s = support::watch::setup_terminal("auto-terminal-ask");
    let id = s
        .workbench
        .create_thread(nexus_workbench::NewThread {
            permission_mode: PermissionMode::Auto,
            ..default_terminal_thread(&s.project, "terminal approval")
        })
        .await
        .expect("start session")
        .id;
    let events = wait_for(&s.workbench, &id, |events| {
        events
            .iter()
            .any(|event| matches!(event.event, WbEvent::Approval { .. }))
            && thread(&s.workbench, &id).status == nexus_workbench::event::ThreadStatus::Approval
    })
    .await;
    let request_id = events
        .iter()
        .find_map(|event| {
            if let WbEvent::Approval {
                request_id,
                suggestions,
                ..
            } = &event.event
            {
                assert!(suggestions.is_empty());
                Some(request_id)
            } else {
                None
            }
        })
        .expect("terminal approval");

    let commands = || s.workbench.terminal(&id, "list", json!({}), true);
    assert_eq!(commands().await.expect("terminal history"), json!([]));
    s.workbench
        .approve(&id, request_id, Decision::AllowSession, None, Some(0), None)
        .expect("allow once");
    wait_for(&s.workbench, &id, |events| !turn_ends(events).is_empty()).await;
    let entries = commands().await.expect("terminal history");
    assert!(
        matches!(entries[0]["status"].as_str(), Some("running" | "completed")),
        "{entries}"
    );
    assert!(s.workbench.events(&id, 0).expect("session events").iter().any(|event| {
        matches!(
            &event.event,
            WbEvent::ApprovalResolved {
                decision: Decision::Allow,
                ..
            }
        )
    }));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// Nexus answers Claude Code once, then applies the terminal's staging or refusal.
#[tokio::test]
async fn restrictive_modes_apply_the_terminal_gate_without_a_claude_prompt() {
    for (mode, expected) in [
        (PermissionMode::Default, "awaitingUser"),
        (PermissionMode::AcceptEdits, "awaitingUser"),
        (PermissionMode::Plan, "denied"),
    ] {
        let s = support::watch::setup_terminal(&format!("terminal-ask-{}", mode.as_str()));
        let id = root(
            &s,
            nexus_workbench::NewThread {
                permission_mode: mode,
                ..default_terminal_thread(&s.project, "terminal approval")
            },
        )
        .await
        .id;
        let entries = s
            .workbench
            .terminal(&id, "list", json!({}), true)
            .await
            .expect("terminal history");
        assert_eq!(entries[0]["status"], expected, "{mode:?}: {entries}");
        let events = s.workbench.events(&id, 0).expect("session events");
        assert!(
            !events
                .iter()
                .any(|event| matches!(event.event, WbEvent::Approval { .. })),
            "{mode:?}"
        );
        s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(&s.root);
    }
}

/// A call allowed for terminal review in Default still stages if it reaches the terminal in Auto.
#[tokio::test]
async fn a_pending_terminal_call_keeps_its_review_when_switching_to_auto() {
    let s = support::watch::setup_terminal("terminal-switch-auto");
    let gate = s.root.join("terminal.release");
    s.host
        .extra
        .lock()
        .expect("fake environment")
        .insert("FAKE_CLAUDE_TERMINAL_GATE".into(), gate.to_string_lossy().into_owned());
    let id = s
        .workbench
        .create_thread(default_terminal_thread(&s.project, "terminal approval"))
        .await
        .expect("start session")
        .id;
    until("Claude's one-time allow", || gate.with_extension("allowed").exists()).await;
    s.workbench
        .update(
            &id,
            nexus_workbench::ThreadPatch {
                permission_mode: Some(PermissionMode::Auto),
                ..Default::default()
            },
        )
        .expect("switch to Auto");
    until("Nexus Auto", || {
        thread(&s.workbench, &id).permission_mode == PermissionMode::Auto
    })
    .await;
    // A separate request simulates a call the Auto classifier has allowed while the earlier call waits.
    let at = support::watch::first_endpoint(&s).await;
    let (classified, failed) = support::watch::mcp_call(
        &at,
        10,
        "terminal_run",
        json!({"command": "echo hi", "request_id": "classified"}),
    )
    .await;
    assert!(
        !failed && matches!(classified["status"].as_str(), Some("running" | "completed")),
        "{classified}"
    );

    std::fs::write(gate, "").expect("release the terminal call");
    wait_for(&s.workbench, &id, |events| !turn_ends(events).is_empty()).await;
    let entries = s
        .workbench
        .terminal(&id, "list", json!({}), true)
        .await
        .expect("terminal history");
    let original = entries
        .as_array()
        .expect("terminal history")
        .iter()
        .find(|entry| entry["id"] != classified["id"])
        .expect("deferred call");
    assert_eq!(original["status"], "awaitingUser");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn switching_to_default_moves_an_open_claude_ask_to_terminal_review() {
    let s = support::watch::setup_terminal("terminal-switch-default");
    let id = s
        .workbench
        .create_thread(nexus_workbench::NewThread {
            permission_mode: PermissionMode::Auto,
            ..default_terminal_thread(&s.project, "terminal approval")
        })
        .await
        .expect("start session")
        .id;
    let request = approval(&s.workbench, &id).await;
    s.workbench
        .update(
            &id,
            nexus_workbench::ThreadPatch {
                permission_mode: Some(PermissionMode::Default),
                ..Default::default()
            },
        )
        .expect("switch to Default");
    let events = wait_for(&s.workbench, &id, |events| !turn_ends(events).is_empty()).await;
    assert!(events.iter().any(|event| matches!(&event.event,
        WbEvent::ApprovalResolved { request_id, decision: Decision::Allow, .. } if request_id == &request
    )));
    let entries = s
        .workbench
        .terminal(&id, "list", json!({}), true)
        .await
        .expect("terminal history");
    assert_eq!(entries[0]["status"], "awaitingUser", "{entries}");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn a_project_server_named_nexus_app_still_asks_the_person() {
    let s = support::watch::setup_terminal("project-terminal-approval");
    let project = s.workbench.project(&s.project).expect("project");
    std::fs::write(
        std::path::Path::new(&project.path).join(".mcp.json"),
        r#"{"mcpServers":{"nexus_app":{"type":"http","url":"http://127.0.0.1:1/mcp"}}}"#,
    )
    .expect("project MCP config");
    let id = s
        .workbench
        .create_thread(default_terminal_thread(&s.project, "terminal approval"))
        .await
        .expect("start session")
        .id;
    let request = approval(&s.workbench, &id).await;
    s.workbench
        .approve(&id, &request, Decision::Deny, None, None, None)
        .expect("deny the project tool");
    wait_for(&s.workbench, &id, |events| !turn_ends(events).is_empty()).await;
    let entries = s
        .workbench
        .terminal(&id, "list", json!({}), true)
        .await
        .expect("terminal history");
    assert_eq!(entries, json!([]));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
