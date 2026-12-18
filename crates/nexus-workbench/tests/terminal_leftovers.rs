//! Commands an agent leaves running when its turn ends: the reminder that names them, `keep_running`, and
//! `terminal_stop`.

use crate::support;

use nexus_workbench::event::{StoredEvent, WbEvent};
use serde_json::json;
use support::watch::*;
use support::*;

fn reminders(events: &[StoredEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.event {
            WbEvent::Notice { text, .. } if text.contains(" still running after your turn ended: ") => {
                Some(text.clone())
            }
            _ => None,
        })
        .collect()
}

async fn run(s: &Setup, thread: &str, request_id: &str, args: serde_json::Value) -> String {
    let mut args = args;
    args["request_id"] = json!(request_id);
    let started = s
        .workbench
        .terminal(thread, "run", args, false)
        .await
        .expect("agent terminal_run");
    started["id"].as_str().expect("command id").to_string()
}

/// A turn that ends with an agent's command running names it once. A watched command, one marked `keep_running`,
/// one that ended, and one with a running sub-agent are skipped. `terminal_stop` ends the named command group.
#[tokio::test]
async fn a_turn_end_names_each_command_left_running_once_and_terminal_stop_ends_it() {
    let s = setup_terminal("leftovers");
    let thread = idle_session(&s).await;
    let wb = &s.workbench;

    // A server that backgrounds a child, the way `npm run dev &` would: stop must end the whole group.
    let left = run(
        &s,
        &thread.id,
        "left",
        json!({"command": "sleep 600 & sleep 600; wait"}),
    )
    .await;
    let kept = run(
        &s,
        &thread.id,
        "kept",
        json!({"command": "sleep 601", "keep_running": true}),
    )
    .await;
    let watched = run(
        &s,
        &thread.id,
        "watched",
        json!({"command": "sleep 602", "watch": true}),
    )
    .await;
    let ended = run(&s, &thread.id, "ended", json!({"command": "true"})).await;
    wait_command_ended(wb, &thread.id, &ended).await;

    wb.send(&thread.id, "review in background")
        .await
        .expect("a turn that ends");
    let events = wait_for(wb, &thread.id, |events| !reminders(events).is_empty()).await;
    // The turn is over: the server the agent kept still holds the computer, and a cloud machine, awake.
    let holds = wb.holds();
    assert!(
        holds
            .iter()
            .any(|hold| hold.title == "sleep 601" && hold.activity == nexus_workbench::awake::Activity::Command),
        "{holds:?}"
    );
    let named = reminders(&events);
    assert_eq!(named.len(), 1, "{named:?}");
    assert!(
        named[0].starts_with("This command you started is still running"),
        "{}",
        named[0]
    );
    let list = wb
        .terminal(&thread.id, "list", json!({}), true)
        .await
        .expect("list terminals");
    let review = list
        .as_array()
        .expect("command list")
        .iter()
        .find(|entry| entry["command"] == "sleep 603")
        .expect("the sub-agent started a shared terminal");
    assert_eq!(review["status"], "running", "{review}");
    assert!(
        review["parentAgentId"]
            .as_str()
            .is_some_and(|id| id.starts_with("toolu_review_")),
        "{review}"
    );
    let subagent = review["id"].as_str().expect("sub-agent command id");
    assert!(named[0].contains(&format!("({left})")), "{}", named[0]);
    for quiet in [kept.as_str(), watched.as_str(), ended.as_str(), subagent] {
        assert!(!named[0].contains(quiet), "{}", named[0]);
    }
    assert!(named[0].contains("terminal_stop"), "{}", named[0]);

    // The reminder's own turn ends with the same command running: it is not named again.
    wait_for(wb, &thread.id, |events| {
        events
            .iter()
            .filter(|e| matches!(e.event, WbEvent::TurnEnd { .. }))
            .count()
            >= 3
    })
    .await;
    wb.send(&thread.id, "again").await.expect("another turn");
    let events = wait_for(wb, &thread.id, |events| {
        events
            .iter()
            .filter(|e| matches!(e.event, WbEvent::TurnEnd { .. }))
            .count()
            >= 4
    })
    .await;
    assert_eq!(reminders(&events).len(), 1, "{:?}", reminders(&events));

    // The agent stops it: no lease needed, and the stop is idempotent.
    let stopped = wb
        .terminal(&thread.id, "stop", json!({"id": left}), false)
        .await
        .expect("agent terminal_stop");
    assert_eq!(stopped["stopRequested"], true, "{stopped}");
    wait_command_ended(wb, &thread.id, &left).await;
    let again = wb
        .terminal(&thread.id, "stop", json!({"id": left}), false)
        .await
        .expect("a second stop returns the ended command");
    assert_eq!(again["status"], "interrupted", "{again}");

    for id in [kept.as_str(), watched.as_str(), subagent] {
        wb.terminal(&thread.id, "stop", json!({"id": id}), false)
            .await
            .expect("agent terminal_stop");
        wait_command_ended(wb, &thread.id, id).await;
    }
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// A kept command is not waited on, also when it is watched; only the person can say otherwise (`move`).
#[tokio::test]
async fn a_kept_command_is_not_waited_on_until_the_person_moves_it() {
    let s = setup_terminal("leftovers-waits");
    let thread = idle_session(&s).await;
    let wb = &s.workbench;
    let kept = run(
        &s,
        &thread.id,
        "kept",
        json!({"command": "sleep 600", "keep_running": true, "watch": true}),
    )
    .await;
    let listed = wb
        .terminal(&thread.id, "list", json!({}), true)
        .await
        .expect("list terminals");
    let entry = listed
        .as_array()
        .expect("command list")
        .iter()
        .find(|entry| entry["id"] == kept.as_str())
        .expect("the kept command")
        .clone();
    assert_eq!(entry["waits"], false, "{entry}");

    let refused = wb
        .terminal(&thread.id, "move", json!({"id": kept, "waits": true}), false)
        .await
        .expect_err("the agent cannot move it");
    assert_eq!(refused, "terminal_user_action_required");
    let moved = wb
        .terminal(&thread.id, "move", json!({"id": kept, "waits": true}), true)
        .await
        .expect("the person moves it");
    assert!(moved.get("waits").is_none(), "waited on, so not sent: {moved}");

    wb.terminal(&thread.id, "stop", json!({"id": kept}), false)
        .await
        .expect("agent terminal_stop");
    wait_command_ended(wb, &thread.id, &kept).await;
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// The agent cannot stop a command the person took over, and `keep_running` belongs to `terminal_run` alone.
#[tokio::test]
async fn terminal_stop_needs_agent_control_and_keep_running_needs_terminal_run() {
    let s = setup_terminal("leftovers-control");
    let thread = idle_session(&s).await;
    let wb = &s.workbench;

    let id = run(&s, &thread.id, "taken", json!({"command": "sleep 600"})).await;
    wb.terminal(&thread.id, "take", json!({"id": id}), true)
        .await
        .expect("the person takes it over");
    let refused = wb
        .terminal(&thread.id, "stop", json!({"id": id}), false)
        .await
        .expect_err("the person controls it");
    assert!(refused.starts_with("terminal_user_control:"), "{refused}");

    let refused = wb
        .terminal(
            &thread.id,
            "open",
            json!({"request_id": "sh", "keep_running": true}),
            false,
        )
        .await
        .expect_err("terminal_open refuses keep_running");
    assert!(refused.starts_with("terminal_invalid_arguments:"), "{refused}");

    wb.terminal(&thread.id, "stop", json!({"id": id}), true)
        .await
        .expect("the person stops it");
    wait_command_ended(wb, &thread.id, &id).await;
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
