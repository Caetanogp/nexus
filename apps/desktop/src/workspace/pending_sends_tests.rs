//! A message sent to the open session shows in its transcript, with the now line under it, until the log has it.
use core::prelude::v1::test;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use crate::cloud::CloudState;
use crate::code::Block;
use crate::code::cloud_children::tests;
use crate::outgoing::last_logged;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{Auth, View, Workspace};

/// Session `t_1` open with its log loaded; `machines` are the cloud machines the window knows.
fn open_session(
    cx: &mut TestAppContext,
    machines: Vec<crate::machines::CloudView>,
) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        workspace.set_cloud_machines(machines);
        let mut view = crate::workspace::code_view::new_code_view("t_1".into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    (workspace, cx)
}

/// Sends `text` as message `id`, as the composer does.
fn send(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, id: &str, text: &str) {
    workspace.update(cx, |workspace, cx| {
        let View::Code(view) = &workspace.view else {
            unreachable!()
        };
        let after = last_logged(view.loaded, &view.blocks);
        let place = workspace.cloud_ui.outgoing.place_for("t_1", workspace.code_running());
        let outgoing = &mut workspace.cloud_ui.outgoing;
        outgoing.sent("t_1", id.into(), text.into(), after, place);
        workspace.start_send_clock();
        cx.notify();
    });
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector).is_some()
}

fn user(seq: i64, text: &str) -> Block {
    Block::User {
        seq,
        at: 0,
        text: text.into(),
        from: None,
        rewound: false,
        images: 0,
        image_data: Vec::new(),
    }
}

#[gpui_kit::test]
fn a_sent_message_shows_with_the_now_line_until_the_log_has_it(cx: &mut TestAppContext) {
    let (workspace, cx) = open_session(cx, Vec::new());
    assert!(!drawn(cx, "code-working-line"), "an idle session has no now line");
    send(&workspace, cx, "m_1", "Now open a PR and link the issue.");
    assert!(drawn(cx, "outgoing-message-0"), "the message shows at once");
    assert!(
        !drawn(cx, "waiting-receipt"),
        "no machine to wait for: the now line speaks"
    );
    assert!(drawn(cx, "code-working-line"), "the now line starts with the send");

    // The log has the message: its own row takes the bubble's place, and the line goes on until the turn begins.
    workspace.update(cx, |workspace, cx| {
        if let View::Code(view) = &mut workspace.view {
            view.blocks.push(user(3, "Now open a PR and link the issue."));
            // One row per block, then the tail, as a read of the log leaves the list.
            let rows = view.list.item_count();
            view.list.splice(0..rows, view.blocks.len() + 1);
        }
        cx.notify();
    });
    assert!(!drawn(cx, "outgoing-message-0"), "it never shows twice");
    assert!(drawn(cx, "code-working-line"), "still on its way to the agent");

    // The send ended with no turn running (a native command, say): the line leaves with it.
    workspace.update(cx, |workspace, cx| {
        workspace.cloud_ui.outgoing.answered("t_1", "m_1");
        workspace.sync_working();
        cx.notify();
    });
    assert!(!drawn(cx, "code-working-line"), "nothing is on its way");
}

#[gpui_kit::test]
fn a_message_waiting_for_a_cloud_machine_shows_once_where_it_was_placed(cx: &mut TestAppContext) {
    let machine = tests::machine("cm_1", "t_1", CloudState::Starting);
    let (workspace, cx) = open_session(cx, vec![machine]);
    workspace.update(cx, |workspace, cx| workspace.sending_to_cloud("t_1", cx));
    send(&workspace, cx, "m_1", "Pick this up after the restart");
    // It starts the next turn: in the transcript with one check (`outgoing.rs`), not on the queue as well.
    assert!(
        drawn(cx, "outgoing-message-0"),
        "the transcript shows it while the machine wakes"
    );
    assert!(drawn(cx, "waiting-receipt"), "with its one check");
    assert!(!drawn(cx, "on-queue-outgoing-0"), "not on the queue as well");

    // One sent behind it waits on the queue, not in the transcript as well.
    send(&workspace, cx, "m_2", "Then add a test for it");
    assert!(drawn(cx, "on-queue-outgoing-0"), "the queue shows the second");
    assert!(!drawn(cx, "outgoing-message-1"), "not in the transcript as well");
}
