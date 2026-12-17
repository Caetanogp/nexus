//! A message sent to a session whose cloud machine is starting back up shows in the queue until the machine takes it.
use core::prelude::v1::test;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use crate::cloud::CloudState;
use crate::code::cloud_children::tests;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{Auth, View, Workspace};

/// Session `cs_1` open, on cloud machine `cm_1` that is starting back up.
fn starting_machine(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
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
        workspace.cloud_machines = vec![tests::machine("cm_1", "cs_1", CloudState::Starting)];
        let mut view = crate::workspace::code_view::new_code_view("cs_1".into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn outgoing_row_drawn(cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds("on-queue-outgoing-0").is_some()
}

#[gpui_kit::test]
fn a_message_to_a_starting_machine_waits_in_the_queue(cx: &mut TestAppContext) {
    let (workspace, cx) = starting_machine(cx);
    workspace.update(cx, |workspace, cx| {
        // Before, only a sleeping machine was marked: a starting one showed the message nowhere.
        workspace.sending_to_cloud("cs_1");
        assert!(
            workspace.cloud_delivering("cs_1"),
            "the session shows its message on its way"
        );
        workspace
            .cloud_ui
            .outgoing
            .sent("cs_1", "Pick this up after the restart".into(), None);
        cx.notify();
    });
    assert!(outgoing_row_drawn(cx), "the message waits in the queue");
    workspace.update(cx, |workspace, cx| {
        workspace.cloud_ui.outgoing.answered("cs_1");
        cx.notify();
    });
    assert!(!outgoing_row_drawn(cx), "taken by the machine, it leaves the queue");
}

#[gpui_kit::test]
fn a_message_for_a_session_its_machine_lost_comes_back_in_words_inside_the_composer(cx: &mut TestAppContext) {
    let (workspace, cx) = starting_machine(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(760.), gpui_kit::px(700.)));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.unsent(
            "cs_1",
            "And the tests".into(),
            Default::default(),
            "No session cs_1.".into(),
            window,
            cx,
        );
        let note = workspace.composer.state(cx).note.clone().expect("the reason");
        assert!(!note.contains("cs_1"), "{note}");
        assert_eq!(workspace.composer.text.read(cx).value().to_string(), "And the tests");
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let line = cx.debug_bounds("composer-note-line").expect("the note");
    let text = cx.debug_bounds("composer-note-text").expect("its words");
    assert!(text.right() <= line.right(), "{text:?} in {line:?}");
}
