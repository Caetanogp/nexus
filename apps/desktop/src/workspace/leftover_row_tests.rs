//! The reminders of commands left running and of a silent watched command draw as step rows, with the command's state
//! now at the right end. Headless: a session's transcript over a command list the test answers.

use super::*;
use crate::code::Transcript;
use crate::side::shared_terminals::SharedTerminals;
use crate::workspace::machine_source::MachineSource;
use core::prelude::v1::test;
use nexus_workbench::event::WbEvent;
use serde_json::{Value, json};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

const SESSION: &str = "leftover-row";
const ONE: &str = "This command you started is still running after your turn ended: \"npm run dev\" (cmd-1). Stop it if \
    you no longer need it with terminal_stop. Keep one running only when the person needs it, such as a server they \
    asked for, and tell them.";
const SEVERAL: &str = "These commands are still running after your turn ended: \"npm run dev\" (cmd-1), \"cargo watch\" \
    (cmd-2), started by sub-agent \"Review PR\". Stop each one you no longer need with terminal_stop. Keep one running \
    only when the person needs it, such as a server they asked for, and tell them.";
const SILENT: &str = "The watched command \"cargo test\" (cmd-1) has printed nothing for 15 min; it may be hung. Check \
    it with terminal_read, or stop it with terminal_stop.";

fn command(id: &str, status: &str) -> Value {
    json!({"id": id, "name": "npm run dev", "command": "npm run dev", "cwd": "/work", "status": status,
        "private": false, "exitCode": null, "owner": "agent"})
}

type Calls = Arc<Mutex<Vec<(String, Value)>>>;

/// A session whose transcript holds `notices`, and whose host lists `commands`. Returns the host's other calls.
fn fixture<'a>(
    cx: &'a mut TestAppContext,
    notices: &[&str],
    commands: Vec<Value>,
) -> (Entity<Workspace>, Calls, &'a mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let data = tempfile::tempdir().unwrap();
    let (runner, _) = crate::code_run::test_runner(data.path().into(), "https://gateway|org");
    let calls: Calls = Arc::default();
    let seen = calls.clone();
    runner.fixture_terminal(move |_, op, args, _| {
        let (send, read) = futures::channel::oneshot::channel();
        let _ = send.send(Ok(match op.as_str() {
            "list" => json!(commands),
            "read" => json!({"bytes": [], "next": 0, "truncated": false}),
            _ => {
                seen.lock().unwrap().push((op, args));
                json!({})
            }
        }));
        read
    });
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace._code_poll = Task::ready(());
        workspace.runner = None;
        workspace.code = None;
        let mut view = crate::workspace::code_view::new_code_view(SESSION.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(SESSION);
        let list = cx.new(|cx| SharedTerminals::new(Rc::new(runner), SESSION.into(), window, cx));
        list.update(cx, |list, cx| list.monitor(true, cx));
        workspace.side.fixture_commands(SESSION, list);
        workspace
    });
    let events = std::iter::once(WbEvent::User {
        text: "Start the page".into(),
        images: Vec::new(),
        from: None,
        inbox_ids: vec![],
    })
    .chain(notices.iter().map(|text| WbEvent::Notice { text: (*text).into() }));
    let transcript = Transcript::of(
        events
            .enumerate()
            .map(|(ix, event)| (ix as i64 + 1, ix as i64 + 1, event))
            .collect(),
    );
    workspace.update(cx, |workspace, cx| {
        if let View::Code(view) = &mut workspace.view {
            view.set(transcript, cx);
        }
        cx.notify();
    });
    cx.run_until_parked();
    draw(cx);
    (workspace, calls, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx)
    });
}

#[gpui_kit::test]
fn one_command_is_one_line_and_its_stop_stops_it(cx: &mut TestAppContext) {
    let (_workspace, calls, cx) = fixture(cx, &[ONE], vec![command("cmd-1", "running")]);
    let row = cx.debug_bounds("left-running-1-0").expect("the row");
    assert!(row.size.height <= px(28.), "one line: {row:?}");
    assert!(cx.debug_bounds("notice-text").is_none(), "not the agent's sentence");
    let stop = cx.debug_bounds("row-left-running-stop-cmd-1").expect("its Stop");
    assert!(
        stop.right() <= row.right() && stop.left() > row.center().x,
        "{stop:?} in {row:?}"
    );
    cx.simulate_mouse_move(row.center(), None, Modifiers::default());
    draw(cx);
    cx.simulate_click(stop.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(*calls.lock().unwrap(), [("stop".to_string(), json!({"id": "cmd-1"}))]);
}

#[gpui_kit::test]
fn a_command_that_ended_or_is_not_known_has_no_stop(cx: &mut TestAppContext) {
    let (_workspace, _, cx) = fixture(cx, &[ONE], vec![command("cmd-1", "interrupted")]);
    assert!(cx.debug_bounds("left-running-1-0").is_some());
    assert!(cx.debug_bounds("row-left-running-stop-cmd-1").is_none());
}

#[gpui_kit::test]
fn a_command_the_list_lost_still_has_its_row(cx: &mut TestAppContext) {
    let (_workspace, _, cx) = fixture(cx, &[ONE], vec![]);
    assert!(cx.debug_bounds("left-running-1-0").is_some());
    assert!(cx.debug_bounds("row-left-running-stop-cmd-1").is_none());
}

#[gpui_kit::test]
fn several_commands_fold_into_one_row_that_opens(cx: &mut TestAppContext) {
    let (workspace, _, cx) = fixture(
        cx,
        &[SEVERAL],
        vec![command("cmd-1", "running"), command("cmd-2", "interrupted")],
    );
    let head = cx.debug_bounds("left-running-fold-1").expect("the fold's head");
    cx.simulate_click(head.center(), Modifiers::default());
    workspace.read_with(cx, |workspace, _| {
        let View::Code(view) = &workspace.view else {
            panic!("the session")
        };
        assert!(view.open_leftovers.contains("cmd-1"));
    });
    draw(cx);
    let first = cx.debug_bounds("left-running-1-0").expect("the first command");
    let second = cx.debug_bounds("left-running-1-1").expect("the second command");
    assert!(head.top() < first.top() && first.top() < second.top());
}

#[gpui_kit::test]
fn a_silent_command_draws_as_a_row_and_other_notices_stay_dividers(cx: &mut TestAppContext) {
    let (_workspace, _, cx) = fixture(
        cx,
        &[SILENT, "Compacted the conversation."],
        vec![command("cmd-1", "running")],
    );
    let row = cx.debug_bounds("left-running-1-0").expect("the silent command's row");
    let divider = cx.debug_bounds("notice-text").expect("the other notice");
    assert!(divider.top() > row.top());
}

#[test]
fn the_right_end_says_the_state_in_a_word() {
    let says = |state| end(&state);
    let running = |age: &str| CommandState::Running { age: Some(age.into()) };
    assert_eq!(says(running("4m")), ("Running 4m".into(), false));
    assert_eq!(says(running("now")), ("Running".into(), false));
    assert_eq!(
        says(CommandState::Stopping { shimmers: false }),
        ("Stopping…".into(), false)
    );
    assert_eq!(says(CommandState::Stopped), ("Stopped".into(), false));
    assert_eq!(says(CommandState::Exited(0)), ("exit 0".into(), false));
    assert_eq!(says(CommandState::Exited(101)), ("exit 101".into(), true));
}

#[test]
fn a_fold_counts_only_what_still_runs() {
    let now = |state| {
        Some(CommandNow {
            title: "npm run dev".into(),
            state,
            since: None,
            stops: false,
        })
    };
    let running = || now(CommandState::Running { age: None });
    let stopping = now(CommandState::Stopping { shimmers: false });
    assert_eq!(
        still_running(&[running(), stopping, None]).as_deref(),
        Some("2 running")
    );
    assert_eq!(still_running(&[now(CommandState::Stopped), None]), None);
}
