//! Another session's message to a busy Code session (the agent inbox, §3.8 of the inbox design): it never waits on
//! the composer as the person's message, Send now's keys never send it, and it shows as one transcript block that
//! waits pinned and turns delivered where its turn starts. Headless, with the session's commands recorded.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::{Entity, TestAppContext, VisualTestContext, WindowAppearance};
use nexus_workbench::event::{InboxRelation, InboxStatus, Sender, WbEvent};
use serde_json::Value;

use crate::code::{Block, CodeProject, Transcript};
use crate::palette::{Palette, ThemeChoice};
use crate::workspace::machine_source::MachineSource;
use crate::workspace::runs::Runs;
use crate::workspace::session_keys::tests::session;
use crate::workspace::{Auth, View, Workspace};

type Calls = Arc<Mutex<Vec<(&'static str, Value)>>>;

const SESSION: &str = "busy";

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
        let mut busy = session(SESSION);
        busy.project_id = "project".into();
        workspace.projects = vec![CodeProject {
            id: "project".into(),
            name: "project".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![busy],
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
        workspace.code_state.run_fixtures.insert(SESSION.into(), runs);
        let mut view = crate::workspace::code_view::new_code_view(SESSION.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(SESSION);
        workspace
    });
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    (workspace, cx, calls)
}

/// A workspace that draws the Code session's transcript, as `session_message_tests` draws it: no runner, no machine.
fn drawn(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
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
        workspace.auth = Auth::SignedIn;
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.runner = None;
        workspace.code = None;
        let mut view = crate::workspace::code_view::new_code_view(SESSION.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(SESSION);
        workspace
    });
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    workspace.update(cx, |workspace, _| {
        let mut busy = session(SESSION);
        busy.project_id = "project".into();
        workspace.projects = vec![CodeProject {
            id: "project".into(),
            name: "project".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![busy],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
    });
    (workspace, cx)
}

fn fix_ci() -> Sender {
    Sender::Session {
        thread_id: "t_ci".into(),
        title: "Fix CI".into(),
    }
}

/// The person's turn runs, and Fix CI's message arrives in the inbox.
fn busy() -> Vec<(i64, i64, WbEvent)> {
    vec![
        (
            1,
            1,
            WbEvent::User {
                text: "Update the release notes".into(),
                images: Vec::new(),
                from: None,
                inbox_ids: vec![],
            },
        ),
        (2, 2, WbEvent::TurnStart { turn_id: "t1".into() }),
        (
            3,
            3,
            WbEvent::Text {
                id: "a".into(),
                text: "Rewriting the headings now.".into(),
                parent: None,
            },
        ),
        (
            4,
            4,
            WbEvent::InboxSent {
                inbox_id: 1,
                from: fix_ci(),
                relation: InboxRelation::Peer,
                text: "CI fails on the link check. Please keep the old anchors.".into(),
                at: 4,
                agent: None,
            },
        ),
    ]
}

/// The turn ends, and the pump carries the message to the agent in a turn of its own.
fn delivered() -> Vec<(i64, i64, WbEvent)> {
    let mut events = busy();
    events.extend([
        (
            5,
            5,
            serde_json::from_value(serde_json::json!({
                "kind": "turnEnd", "turnId": "t1", "status": "completed", "costUsd": null, "durationMs": 1,
                "error": null
            }))
            .expect("a turn end"),
        ),
        (
            6,
            6,
            WbEvent::User {
                text: "<inbox frame>".into(),
                images: Vec::new(),
                from: Some(fix_ci()),
                inbox_ids: vec![1],
            },
        ),
        (
            7,
            6,
            WbEvent::InboxState {
                inbox_id: 1,
                state: InboxStatus::Delivered,
                reason: None,
                delivered_seq: Some(6),
            },
        ),
        (8, 7, WbEvent::TurnStart { turn_id: "t2".into() }),
    ]);
    events
}

fn show(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, events: Vec<(i64, i64, WbEvent)>) {
    workspace.update(cx, |workspace, cx| {
        if let View::Code(view) = &mut workspace.view {
            view.set(Transcript::of(events), cx);
        }
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn blocks(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Block> {
    workspace.read_with(cx, |workspace, _| match &workspace.view {
        View::Code(view) => view.blocks.clone(),
        _ => Vec::new(),
    })
}

fn inbox(blocks: &[Block]) -> Vec<(usize, InboxStatus)> {
    blocks
        .iter()
        .enumerate()
        .filter_map(|(ix, block)| match block {
            Block::Inbox(message) => Some((ix, message.state)),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn an_agent_message_to_a_busy_session_draws_no_on_queue_row(cx: &mut TestAppContext) {
    let (workspace, cx, _) = workspace(cx);
    show(&workspace, cx, busy());
    let shown = blocks(&workspace, cx);
    assert!(!shown.iter().any(|block| matches!(block, Block::Queued { .. })));
    let palette = Palette::for_choice(ThemeChoice::Light, WindowAppearance::Light);
    let tray = workspace.update(cx, |workspace, cx| {
        workspace.render_code_on_queue(palette, cx).is_some()
    });
    assert!(!tray, "nothing waits on the composer as the person's");
}

#[gpui_kit::test]
fn send_now_does_not_send_an_agent_message(cx: &mut TestAppContext) {
    let (workspace, cx, calls) = workspace(cx);
    show(&workspace, cx, busy());
    let force = if cfg!(target_os = "macos") {
        "ctrl-enter"
    } else {
        "ctrl-shift-enter"
    };
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.composer.text.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        workspace.composer.edit(cx, |composer, _| composer.empty = true);
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes(force);
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    let asked: Vec<&'static str> = calls.lock().unwrap().iter().map(|(name, _)| *name).collect();
    assert!(
        !asked.iter().any(|name| matches!(*name, "wb_queue_steer" | "wb_send")),
        "Send now sent something: {asked:?}"
    );
}

#[gpui_kit::test]
fn one_pending_block_turns_delivered_where_its_turn_starts(cx: &mut TestAppContext) {
    let (workspace, cx) = drawn(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    show(&workspace, cx, busy());
    let shown = blocks(&workspace, cx);
    assert_eq!(inbox(&shown), vec![(shown.len() - 1, InboxStatus::Pending)]);
    assert!(
        cx.debug_bounds("inbox-row-1").is_some(),
        "the waiting row draws under the turn"
    );

    show(&workspace, cx, delivered());
    let shown = blocks(&workspace, cx);
    let messages = inbox(&shown);
    assert_eq!(messages.len(), 1, "still one block: {shown:?}");
    let (ix, state) = messages[0];
    assert_eq!(state, InboxStatus::Delivered);
    assert!(
        matches!(shown.get(ix.wrapping_sub(1)), Some(Block::Turn { seq: 5, .. })),
        "the delivered block sits after the turn it waited for, where its own turn starts: {shown:?}"
    );
    // The carrying row draws no second block.
    assert!(
        !shown
            .iter()
            .any(|block| matches!(block, Block::User { from: Some(_), .. }))
    );
    assert!(cx.debug_bounds("inbox-row-1").is_some(), "the delivered row draws");
}

#[gpui_kit::test]
fn an_expanded_inbox_row_copies_the_message_body(cx: &mut TestAppContext) {
    let (workspace, cx) = drawn(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let raw = "**Please keep the anchors.**  \n\n- First heading\n- Last heading\n";
    let mut events = delivered();
    let WbEvent::InboxSent { text, .. } = &mut events[3].2 else {
        panic!("expected the inbox message");
    };
    *text = raw.into();
    show(&workspace, cx, events);
    assert!(cx.debug_bounds("inbox-body-1-copy").is_none());
    let row = cx.debug_bounds("inbox-row-1").unwrap();
    let head = gpui_kit::point(row.center().x, row.origin.y + gpui_kit::px(14.));
    cx.simulate_click(head, gpui_kit::Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let copy = cx.debug_bounds("inbox-body-1-copy").unwrap();
    cx.simulate_click(copy.center(), gpui_kit::Modifiers::none());
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
            Some(raw)
        )
    });
    cx.simulate_click(head, gpui_kit::Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("inbox-body-1-copy").is_none());
}

#[gpui_kit::test]
fn an_inbox_body_keeps_its_layout_when_the_pop_ends(cx: &mut TestAppContext) {
    check_inbox_pop(cx, false);
}

#[gpui_kit::test]
fn a_grouped_inbox_body_keeps_its_layout_when_the_pop_ends(cx: &mut TestAppContext) {
    check_inbox_pop(cx, true);
}

fn check_inbox_pop(cx: &mut TestAppContext, grouped: bool) {
    let (workspace, cx) = drawn(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let mut events = busy();
    let WbEvent::InboxSent { text, at, .. } = &mut events[3].2 else {
        panic!("expected the inbox message");
    };
    *text = format!("**Report**\n\n{}\n\n**End.**", "[reference]: /synthetic\n".repeat(200));
    assert!(text.len() > 4096);
    *at = crate::code::now_ms();
    if grouped {
        events.push((
            5,
            5,
            WbEvent::InboxSent {
                inbox_id: 2,
                from: fix_ci(),
                relation: InboxRelation::Peer,
                text: "Another message".into(),
                at: 5,
                agent: None,
            },
        ));
    }
    show(&workspace, cx, events);
    if grouped {
        // The waiting group uses the PINNED fold key.
        let group = cx.debug_bounds("inbox-group-9223372036854775806").unwrap();
        cx.simulate_click(group.center(), gpui_kit::Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("inbox-row-2").is_some());
    }
    let row = cx.debug_bounds("inbox-row-1").unwrap();
    let head = gpui_kit::point(row.center().x, row.top() + gpui_kit::px(14.));
    cx.simulate_click(head, gpui_kit::Modifiers::none());
    let paint_at = |cx: &mut VisualTestContext, at| {
        workspace.update(cx, |workspace, cx| {
            let View::Code(view) = &mut workspace.view else {
                panic!("expected Code view");
            };
            let message = view
                .blocks
                .iter_mut()
                .find_map(|block| match block {
                    Block::Inbox(message) if message.inbox_id == 1 => Some(message),
                    _ => None,
                })
                .unwrap();
            message.at = at;
            cx.notify();
        });
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    };
    paint_at(cx, crate::code::now_ms());
    cx.run_until_parked();
    paint_at(cx, crate::code::now_ms());
    let body = "inbox-body-1-text";
    let before = cx.debug_bounds(body).expect("the parsed inbox body is visible");
    assert!(before.size.height > gpui_kit::px(22.));
    paint_at(cx, 1);
    assert_eq!(cx.debug_bounds(body), Some(before));
}
