//! A watched command's exit notice draws as its step row, never as a divider whose stub of a hairline reads as "-".
//! Other notices keep the divider. Headless: the fixture of `tool_row_editor_tests.rs`, with notices for events.

use super::*;
use crate::workspace::machine_source::MachineSource;
use core::prelude::v1::test;
use nexus_workbench::event::WbEvent;
use std::sync::Arc;

const SESSION: &str = "watched-row";

fn fixture<'a>(cx: &'a mut TestAppContext, notices: &[&str]) -> &'a mut VisualTestContext {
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
        workspace._code_poll = Task::ready(());
        workspace.runner = None;
        workspace.code = None;
        let mut view = crate::workspace::code_view::new_code_view(SESSION.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(SESSION);
        workspace
    });
    let mut events = vec![WbEvent::User {
        text: "Restack the branches".into(),
        images: Vec::new(),
        from: None,
        inbox_ids: vec![],
    }];
    events.extend(notices.iter().map(|text| WbEvent::Notice { text: (*text).into() }));
    let transcript = Transcript::of(
        events
            .into_iter()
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
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx
}

const WATCHED: &str = "The watched command \"cd /tmp/apps-merge && (bash restack.sh ruyvieira\" \
    (0c3697d0-4e65-48d6-9de5-5c4cdf94100a) exited with code 0. Read its output with terminal_read.";

#[gpui_kit::test]
fn a_watched_commands_end_draws_as_its_step_and_other_notices_as_a_divider(cx: &mut TestAppContext) {
    let cx = fixture(cx, &[WATCHED, "Compacted the conversation."]);
    assert!(cx.debug_bounds("watched-row-1").is_some(), "the watched command's row");
    let divider = cx
        .debug_bounds("notice-text")
        .expect("the other notice stays a divider");
    let row = cx.debug_bounds("watched-row-1").unwrap();
    assert!(
        row.size.height <= px(28.),
        "one line, however long the command: {row:?}"
    );
    assert!(divider.top() > row.top(), "in the transcript's order");
}
