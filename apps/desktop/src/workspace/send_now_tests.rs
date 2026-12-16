//! Enter, Cmd+Enter and Send now's keys in a Code session's composer, as each message reaches the session's server.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use crate::code::{Block, CodeProject};
use crate::workspace::machine_source::MachineSource;
use crate::workspace::runs::Runs;
use crate::workspace::session_keys::tests::session;
use crate::workspace::{Auth, View, Workspace};

type Calls = Arc<Mutex<Vec<(&'static str, Value)>>>;

/// A signed-in workspace with one Code session open, whose commands go to `Calls`.
fn workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext, Calls) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let calls: Calls = Arc::default();
    let sent = calls.clone();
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
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        workspace.projects = vec![CodeProject {
            id: "project".into(),
            name: "project".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![session("keys")],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
        let runs = Runs::deferred(
            "test-machine",
            Arc::new(move |command, args| {
                sent.lock().unwrap().push((command, args));
                let (send, receive) = futures::channel::oneshot::channel();
                let _ = send.send(Ok(Value::Null));
                receive
            }),
        );
        workspace.code_state.run_fixtures.insert("keys".into(), runs);
        let mut view = crate::workspace::code_view::new_code_view("keys".into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    (workspace, cx, calls)
}

/// Types `text` in the composer, presses `keys`, and returns what the session's server was asked to `command`.
fn press(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
    calls: &Calls,
    text: &str,
    keys: &str,
    command: &str,
) -> Value {
    calls.lock().unwrap().clear();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.composer.text.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.focus(window, cx);
        });
        workspace
            .composer
            .edit(cx, |composer, _| composer.empty = text.is_empty());
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes(keys);
    // The send leaves on the runtime's own thread.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        if let Some((_, args)) = calls.lock().unwrap().iter().find(|(name, _)| *name == command) {
            return args.clone();
        }
        assert!(
            Instant::now() < deadline,
            "{keys} sent nothing: {:?}",
            calls.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn enter_queues_and_send_now_sends_into_the_turn(cx: &mut TestAppContext) {
    let (workspace, cx, calls) = workspace(cx);
    let (join, force) = if cfg!(target_os = "macos") {
        ("cmd-enter", "ctrl-enter")
    } else {
        ("ctrl-enter", "ctrl-shift-enter")
    };
    let sent = press(&workspace, cx, &calls, "after this turn", "enter", "wb_send");
    assert_eq!(
        sent,
        json!({ "threadId": "keys", "text": "after this turn", "images": [], "files": [], "queued": true })
    );
    let sent = press(&workspace, cx, &calls, "into this turn", join, "wb_send");
    assert_eq!(
        sent,
        json!({ "threadId": "keys", "text": "into this turn", "images": [], "files": [] })
    );
    let sent = press(&workspace, cx, &calls, "right now", force, "wb_send");
    assert_eq!(
        sent,
        json!({ "threadId": "keys", "text": "right now", "images": [], "files": [] })
    );
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.composer.text.read(cx).value().as_ref(),
            "",
            "Send now's keys type no new line"
        );
    });
}

/// With nothing typed, Send now's keys send the first queued message into the turn, as its row's Send now.
#[gpui_kit::test]
fn send_now_with_nothing_typed_sends_the_first_queued_message(cx: &mut TestAppContext) {
    let (workspace, cx, calls) = workspace(cx);
    let force = if cfg!(target_os = "macos") {
        "ctrl-enter"
    } else {
        "ctrl-shift-enter"
    };
    workspace.update(cx, |workspace, _| {
        let View::Code(view) = &mut workspace.view else {
            unreachable!()
        };
        view.blocks = vec![
            Block::Queued {
                seq: 7,
                text: "first in line".into(),
            },
            Block::Queued {
                seq: 9,
                text: "second".into(),
            },
        ];
    });
    let asked = press(&workspace, cx, &calls, "", force, "wb_queue_steer");
    assert_eq!(asked, json!({ "threadId": "keys", "seq": 7 }));
}

#[gpui_kit::test]
fn enter_shows_a_pending_row_until_the_runner_accepts_the_message(cx: &mut TestAppContext) {
    let (workspace, cx, calls) = workspace(cx);
    let sent = press(&workspace, cx, &calls, "after this turn", "enter", "wb_send");
    assert_eq!(sent["queued"], true);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("on-queue-outgoing-0").is_some());
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_code_events(vec![crate::code_run::CodeEvent::Sent("keys".into())], window, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("on-queue-outgoing-0").is_none());
}
