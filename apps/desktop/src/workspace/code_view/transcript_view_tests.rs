//! The Code session's transcript is a view of its own: a tool's output landing in it draws the transcript again, and
//! not the views that observe the Workspace, such as the sidebar.

use super::*;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::pane::{Region, drawn};
use core::prelude::v1::test;
use nexus_workbench::event::WbEvent;
use serde_json::json;
use std::sync::Arc;

const SESSION: &str = "transcript-view-test";

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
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
        workspace.auth = crate::workspace::Auth::SignedIn;
        // No store read: the test lands the transcript reads itself.
        workspace._code_poll = Task::ready(());
        let mut view = crate::workspace::code_view::new_code_view(SESSION.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(SESSION);
        workspace
    });
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    workspace.update(cx, |workspace, _| {
        let mut session = crate::workspace::session_keys::tests::session(SESSION);
        session.project_id = "proj".into();
        workspace.projects = vec![crate::code::CodeProject {
            id: "proj".into(),
            name: "proj".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![session],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
    });
    (workspace, cx)
}

/// A turn that ran `cargo test`, with its output once `done`.
fn turn(done: bool) -> Transcript {
    let mut events = vec![
        WbEvent::User {
            text: "Run the tests".into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        },
        WbEvent::TurnStart { turn_id: "turn".into() },
        WbEvent::Tool {
            id: "tests".into(),
            name: "Bash".into(),
            input: json!({"command": "cargo test"}),
            parent: None,
        },
    ];
    if done {
        events.push(WbEvent::ToolResult {
            id: "tests".into(),
            output: "test result: ok. 12 passed".into(),
            images: Vec::new(),
            is_error: false,
            truncated: false,
            parent: None,
        });
    }
    Transcript::of(
        events
            .into_iter()
            .enumerate()
            .map(|(ix, event)| (ix as i64 + 1, ix as i64 + 1, event))
            .collect(),
    )
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

#[gpui_kit::test]
fn a_tool_output_draws_the_code_view_and_not_the_window(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.land_code_transcript(Some(Ok((Some(turn(false)), None))), false, cx);
        cx.notify();
    });
    draw(cx);
    let transcript = drawn::count(Region::CodeTranscript);
    let sidebar = drawn::count(Region::Sidebar);
    assert!(transcript > 0, "the Code view drew its transcript");
    assert!(sidebar > 0, "the window drew its sidebar");

    // The command's output lands, as the store poll reads it.
    workspace.update(cx, |workspace, cx| {
        workspace.land_code_transcript(Some(Ok((Some(turn(true)), None))), false, cx);
    });
    draw(cx);
    assert!(
        drawn::count(Region::CodeTranscript) > transcript,
        "the tool's output draws the transcript again"
    );
    assert_eq!(
        drawn::count(Region::Sidebar),
        sidebar,
        "the tool's output leaves the sidebar's last frame"
    );
    workspace.read_with(cx, |workspace, _| {
        let View::Code(view) = &workspace.view else {
            unreachable!()
        };
        assert!(
            view.blocks
                .iter()
                .any(|block| matches!(block, Block::Tool { call_id, .. } if call_id == "tests")),
            "the transcript holds the tool's row"
        );
    });
}

#[gpui_kit::test]
fn a_streamed_token_leaves_the_code_composer_cached(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    workspace.update(cx, |workspace, cx| {
        workspace.land_code_transcript(Some(Ok((Some(turn(false)), None))), false, cx);
        cx.notify();
    });
    for _ in 0..3 {
        draw(cx);
        cx.run_until_parked();
    }
    let composer = drawn::count(Region::Composer);
    assert!(composer > 0, "the Code view drew its composer");
    let transcript = drawn::count(Region::CodeTranscript);

    // The agent writes on: the transcript draws again, the composer keeps its cached frame.
    let draft = nexus_workbench::event::Delta {
        thread_id: SESSION.into(),
        id: "answer".into(),
        text: "Running".into(),
        parent: None,
        offset: None,
    };
    crate::stream::delta_from(&crate::stream::DraftSource::InProcess, &draft);
    workspace.update(cx, |workspace, cx| workspace.sync_stream(cx));
    draw(cx);
    assert!(
        drawn::count(Region::CodeTranscript) > transcript,
        "the streamed text draws the transcript again"
    );
    assert_eq!(
        drawn::count(Region::Composer),
        composer,
        "the composer keeps its cached frame"
    );

    // A read lands: the composer shows what it brings (the queue, the activity, reply chips), so it draws again.
    workspace.update(cx, |workspace, cx| {
        workspace.land_code_transcript(Some(Ok((Some(turn(true)), None))), false, cx);
    });
    draw(cx);
    assert!(
        drawn::count(Region::Composer) > composer,
        "a landed read draws the composer again"
    );
}
