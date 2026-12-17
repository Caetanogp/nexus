use std::sync::Arc;
use std::time::Instant;

use super::*;
use crate::terminal::tests::test_terminals;

fn running(terminals: &Terminals, request: &str) -> Arc<Execution> {
    let entry = terminals
        .stage(
            "",
            "t",
            std::path::PathBuf::from("/unused"),
            &serde_json::json!({"command": request, "request_id": request}),
        )
        .expect("stage");
    entry.state().info.status = "running".into();
    entry
}

#[test]
fn a_turns_end_settles_only_the_commands_with_no_exit_notice() {
    let terminals = test_terminals("", &["t"]);
    let plain = running(&terminals, "npm run dev");
    let watched = running(&terminals, "cargo test");
    watched.state().watch.requested = true;
    assert!(plain.info().waits, "its turn may be reading it");

    terminals.turn_over("elsewhere", "t", &TaskBook::default());
    assert!(plain.info().waits, "another scope's turn");

    terminals.turn_over("", "t", &TaskBook::default());
    assert!(!plain.info().waits, "nothing wakes the agent when it ends");
    assert!(watched.info().waits, "its exit wakes the agent");
}

#[test]
fn a_running_sub_agents_command_is_still_read() {
    let terminals = test_terminals("", &["t"]);
    let entry = running(&terminals, "sleep 5");
    entry.state().info.parent_agent_id = Some("toolu_sub".into());
    let mut book = TaskBook::default();
    let task = |status| crate::terminal::leftover::tests::subagent_task("agent-sub", "toolu_sub", status);
    book.take(task(TaskStatus::Running), Instant::now());
    terminals.turn_over("", "t", &book);
    assert!(entry.info().waits);
    book.take(task(TaskStatus::Completed), Instant::now());
    terminals.turn_over("", "t", &book);
    assert!(!entry.info().waits);
}

#[test]
fn the_persons_move_outlasts_the_turn_and_needs_a_running_command() {
    let terminals = test_terminals("", &["t"]);
    let kept = running(&terminals, "cargo build");
    assert!(kept.move_to(true).expect("moves").waits);
    terminals.turn_over("", "t", &TaskBook::default());
    assert!(kept.info().waits, "the person's choice holds");

    let watched = running(&terminals, "cargo test");
    watched.state().watch.requested = true;
    assert!(!watched.move_to(false).expect("moves").waits);
    assert!(watched.state().watch.requested, "the agent still gets its notice");

    watched.state().info.status = "completed".into();
    assert!(watched.move_to(true).is_err());
}

#[test]
fn an_older_record_reads_as_waited_on() {
    let terminals = test_terminals("", &["t"]);
    let info = running(&terminals, "sleep 1").info();
    let mut json = serde_json::to_value(&info).expect("json");
    assert!(json.get("waits").is_none(), "sent only when no agent waits");
    json["waits"] = false.into();
    assert!(!serde_json::from_value::<Info>(json).expect("reads").waits);
    let older = serde_json::to_value(&info).expect("json");
    assert!(serde_json::from_value::<Info>(older).expect("reads").waits);
}
