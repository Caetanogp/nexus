use std::sync::Arc;

use super::*;
use crate::event::WbEvent;
use crate::terminal::Execution;
use crate::terminal::tests::test_terminals;

/// A command the agent wrote and runs now, under its control.
fn running(terminals: &Terminals, thread: &str, request: &str, command: &str) -> Arc<Execution> {
    let entry = terminals
        .stage(
            "",
            thread,
            std::path::PathBuf::from("/unused"),
            &serde_json::json!({"command": command, "request_id": request}),
        )
        .expect("stage");
    {
        let mut state = entry.state();
        state.info.status = "running".into();
        state.info.agent_written = true;
        state.info.owner = "agent".into();
    }
    entry
}

fn names(leftovers: &[Leftover]) -> Vec<String> {
    leftovers.iter().map(|leftover| leftover.name.clone()).collect()
}

#[test]
fn only_commands_the_agent_left_running_and_still_controls_are_named_and_each_once() {
    let terminals = test_terminals("", &["t", "other"]);
    let book = TaskBook::default();
    running(&terminals, "t", "a", "npm run dev");
    running(&terminals, "t", "b", "sleep 1").state().keep_running = true;
    running(&terminals, "t", "c", "cargo build").state().watch.requested = true;
    running(&terminals, "t", "d", "taken").state().info.owner = "user".into();
    running(&terminals, "t", "e", "typed").state().info.agent_written = false;
    running(&terminals, "t", "f", "secret").state().info.private = true;
    running(&terminals, "t", "g", "done").state().info.status = "completed".into();
    running(&terminals, "t", "h", "shell").state().info.interactive = true;
    running(&terminals, "other", "a", "elsewhere");

    assert_eq!(names(&terminals.take_leftovers("", "t", &book)), ["npm run dev"]);
    // Named once: the agent that keeps it on purpose is not asked again.
    assert!(terminals.take_leftovers("", "t", &book).is_empty());
    // A command started since is named on its own.
    running(&terminals, "t", "i", "python -m http.server");
    assert_eq!(
        names(&terminals.take_leftovers("", "t", &book)),
        ["python -m http.server"]
    );
    // Another scope's session is not this one.
    assert!(terminals.take_leftovers("elsewhere", "other", &book).is_empty());
}

fn terminal_run_tool(call: &str, request_id: &str, command: &str, parent: &str) -> WbEvent {
    WbEvent::Tool {
        id: call.into(),
        name: "mcp__nexus_app__terminal_run".into(),
        input: serde_json::json!({"command": command, "request_id": request_id}),
        parent: Some(parent.into()),
    }
}

fn subagent_tool(request_id: &str, parent: &str) -> WbEvent {
    terminal_run_tool("toolu_terminal", request_id, "sleep 5", parent)
}

fn tool_result(call: &str, parent: &str) -> WbEvent {
    WbEvent::ToolResult {
        id: call.into(),
        output: String::new(),
        images: Vec::new(),
        is_error: true,
        truncated: false,
        parent: Some(parent.into()),
    }
}

#[test]
fn attribution_joins_the_tool_event_and_request_in_either_order() {
    let terminals = test_terminals("", &["t", "other"]);

    terminals.observe_command_parent("", &None, "t", &subagent_tool("early", "toolu_a"));
    let other = running(&terminals, "other", "early", "sleep 5");
    assert_eq!(other.info().parent_agent_id, None);
    let early = running(&terminals, "t", "early", "sleep 5");
    assert_eq!(early.info().parent_agent_id.as_deref(), Some("toolu_a"));

    let late = running(&terminals, "t", "late", "sleep 5");
    assert_eq!(late.info().parent_agent_id, None);
    terminals.observe_command_parent("", &None, "t", &subagent_tool("late", "toolu_b"));
    assert_eq!(late.info().parent_agent_id.as_deref(), Some("toolu_b"));
}

/// A sub-agent's refused `terminal_run` reuses the parent's request id. Stage returns
/// `terminal_request_conflict` and records no second command. The tool event must not attach
/// that sub-agent to the command that already holds the id.
#[test]
fn a_refused_conflicting_call_does_not_attribute_the_command_that_holds_its_request_id() {
    let terminals = test_terminals("", &["t"]);
    let mut book = TaskBook::default();
    let now = std::time::Instant::now();
    book.take(subagent_task("agent-sub", "toolu_sub", TaskStatus::Running), now);
    let parent = running(&terminals, "t", "build", "cargo build --watch");
    terminals.observe_command_parent(
        "",
        &None,
        "t",
        &terminal_run_tool("toolu_sub_call", "build", "npm test", "toolu_sub"),
    );

    assert_eq!(parent.info().parent_agent_id, None);
    assert_eq!(
        names(&terminals.take_leftovers("", "t", &book)),
        ["cargo build --watch"]
    );
}

/// A tool event with no recorded command leaves a pending parent. A refusal before stage, or a
/// permission denial that sends no MCP request, still ends in a tool result. A later command that
/// reuses the request id must not inherit that parent.
#[test]
fn a_call_that_never_reaches_stage_does_not_lend_its_parent_to_a_later_command() {
    let ended = test_terminals("", &["t"]);
    ended.observe_command_parent(
        "",
        &None,
        "t",
        &terminal_run_tool("toolu_call", "build", "sleep 5", "toolu_sub"),
    );
    ended.observe_command_parent("", &None, "t", &tool_result("toolu_call", "toolu_sub"));
    let later = running(&ended, "t", "build", "sleep 5");
    assert_eq!(later.info().parent_agent_id, None);

    // A result for another call leaves this pending parent in place.
    let open = test_terminals("", &["t"]);
    open.observe_command_parent(
        "",
        &None,
        "t",
        &terminal_run_tool("toolu_call", "build", "sleep 5", "toolu_sub"),
    );
    open.observe_command_parent("", &None, "t", &tool_result("toolu_other", "toolu_sub"));
    let inherited = running(&open, "t", "build", "sleep 5");
    assert_eq!(inherited.info().parent_agent_id.as_deref(), Some("toolu_sub"));
}

pub(in crate::terminal) fn subagent_task(task_id: &str, call: &str, status: TaskStatus) -> WbEvent {
    WbEvent::Task {
        task_id: task_id.into(),
        tool_use_id: Some(call.into()),
        task_type: Some("local_agent".into()),
        agent_type: None,
        status,
        description: "Review PR".into(),
        tool_count: None,
        total_tokens: None,
        duration_ms: None,
        detail: None,
    }
}

fn review_task(status: TaskStatus) -> WbEvent {
    subagent_task("agent1", "toolu_a", status)
}

#[test]
fn a_subagents_command_is_named_only_after_the_subagent_ends() {
    for parent in ["toolu_a", "agent1"] {
        let terminals = test_terminals("", &["t"]);
        let mut book = TaskBook::default();
        let now = std::time::Instant::now();
        book.take(review_task(TaskStatus::Running), now);
        let command = running(&terminals, "t", "review", "sleep 5");
        terminals.observe_command_parent("", &None, "t", &subagent_tool("review", parent));

        assert!(terminals.take_leftovers("", "t", &book).is_empty());
        assert!(!command.state().reminded);

        book.take(review_task(TaskStatus::Completed), now);
        let leftovers = terminals.take_leftovers("", "t", &book);
        assert_eq!(names(&leftovers), ["sleep 5"]);
        let notice = format_notice(&leftovers);
        assert!(
            notice.contains(&format!(
                "\"sleep 5\" ({}), started by sub-agent \"Review PR\"",
                command.info().id
            )),
            "{notice}"
        );
        assert!(command.state().reminded);
        assert!(terminals.take_leftovers("", "t", &book).is_empty());
    }
}

fn leftover(id: &str, name: &str) -> Leftover {
    Leftover {
        id: id.into(),
        name: name.into(),
        subagent: None,
    }
}

fn started_by(id: &str, name: &str, subagent: Subagent) -> Leftover {
    Leftover {
        id: id.into(),
        name: name.into(),
        subagent: Some(subagent),
    }
}

#[test]
fn the_notice_names_the_commands_and_says_how_to_stop_them() {
    assert_eq!(
        format_notice(&[leftover("cmd-1", "npm run dev")]),
        "This command you started is still running after your turn ended: \"npm run dev\" (cmd-1). Stop it if you \
         no longer need it with terminal_stop. Keep one running only when the person needs it, such as a server they \
         asked for, and tell them."
    );
    assert_eq!(
        format_notice(&[leftover("cmd-1", "npm run dev"), leftover("cmd-2", "")]),
        "These commands you started are still running after your turn ended: \"npm run dev\" (cmd-1), cmd-2. Stop \
         each one you no longer need with terminal_stop. Keep one running only when the person needs it, such as a \
         server they asked for, and tell them."
    );
    let many: Vec<_> = (1..=7).map(|n| leftover(&format!("cmd-{n}"), "sleep")).collect();
    let text = format_notice(&many);
    assert!(text.contains("\"sleep\" (cmd-5), 2 more. "), "{text}");
    assert!(!text.contains("cmd-6"), "{text}");
}

#[test]
fn the_notice_names_a_subagents_command_in_the_singular_and_the_plural() {
    let tail = "Stop it if you no longer need it with terminal_stop. Keep one running only when the person needs it, \
         such as a server they asked for, and tell them.";
    assert_eq!(
        format_notice(&[started_by("cmd-1", "npm run dev", Subagent::Named("Review PR".into()))]),
        format!(
            "This command is still running after your turn ended: \"npm run dev\" (cmd-1), started by sub-agent \
             \"Review PR\". {tail}"
        )
    );
    let each = "Stop each one you no longer need with terminal_stop. Keep one running only when the person needs \
         it, such as a server they asked for, and tell them.";
    assert_eq!(
        format_notice(&[
            started_by("cmd-1", "npm run dev", Subagent::Named("Review PR".into())),
            started_by("cmd-2", "cargo test", Subagent::Named("Checks".into())),
        ]),
        format!(
            "These commands are still running after your turn ended: \"npm run dev\" (cmd-1), started by sub-agent \
             \"Review PR\", \"cargo test\" (cmd-2), started by sub-agent \"Checks\". {each}"
        )
    );
    assert_eq!(
        format_notice(&[started_by("cmd-1", "npm run dev", Subagent::Unknown)]),
        format!(
            "This command is still running after your turn ended: \"npm run dev\" (cmd-1), started by a sub-agent. {tail}"
        )
    );
}

#[test]
fn the_app_reads_every_notice_back() {
    let read = |id: &str, name: &str, subagent: Option<&str>| LeftoverCommand {
        id: id.into(),
        name: name.into(),
        subagent: subagent.map(str::to_string),
    };
    let back = |leftovers: &[Leftover]| leftover_notice(&format_notice(leftovers)).expect("its own notice");
    // A command may hold what separates the notice's parts.
    let tricky = "cd ~/a; b, (c). Stop it, 2 more";
    for (leftovers, commands) in [
        (
            vec![leftover("cmd-1", "npm run dev")],
            vec![read("cmd-1", "npm run dev", None)],
        ),
        (vec![leftover("cmd-1", "")], vec![read("cmd-1", "", None)]),
        (
            vec![leftover("cmd-1", tricky), leftover("cmd-2", "")],
            vec![read("cmd-1", tricky, None), read("cmd-2", "", None)],
        ),
        (
            vec![
                started_by("cmd-1", "", Subagent::Unknown),
                started_by("cmd-2", "cargo test", Subagent::Named("Review PR, then merge".into())),
                leftover("cmd-3", "sleep 5"),
            ],
            vec![
                read("cmd-1", "", Some("")),
                read("cmd-2", "cargo test", Some("Review PR, then merge")),
                read("cmd-3", "sleep 5", None),
            ],
        ),
    ] {
        assert_eq!(back(&leftovers), LeftoverNotice { commands, more: 0 });
    }
    let many: Vec<_> = (1..=7).map(|n| leftover(&format!("cmd-{n}"), "sleep")).collect();
    let many = back(&many);
    assert_eq!((many.commands.len(), many.more, many.key()), (5, 2, "cmd-1"));
    for other in [
        "",
        "Compacted the conversation.",
        "The watched command \"npm run dev\" (cmd-1) was stopped. Read its output with terminal_read.",
        "This command you started is still running after your turn ended: ",
    ] {
        assert_eq!(leftover_notice(other), None, "{other}");
    }
}

#[test]
fn an_unknown_parent_is_called_a_subagent_and_not_its_tool_id() {
    let terminals = test_terminals("", &["t"]);
    let book = TaskBook::default();
    let command = running(&terminals, "t", "build", "sleep 5");
    terminals.observe_command_parent("", &None, "t", &subagent_tool("build", "toolu_01unknown"));
    let notice = format_notice(&terminals.take_leftovers("", "t", &book));
    assert!(
        notice.contains(&format!("\"sleep 5\" ({}), started by a sub-agent", command.info().id)),
        "{notice}"
    );
    assert!(!notice.contains("toolu_01unknown"), "{notice}");
    assert!(notice.starts_with("This command is still running"), "{notice}");
}

/// Readers find some notices by their text (`Workbench::steer_notice`): this one matches none of them.
#[test]
fn the_notice_matches_no_other_notice_reader() {
    let text = format_notice(&[leftover("cmd-1", "npm run dev")]);
    assert!(crate::terminal::watch::watch_notice(&text).is_none());
    assert!(!text.starts_with(crate::moving::MOVED));
    assert!(!text.contains("compacted the conversation"));
    assert!(!text.starts_with("The watched "));
}
