//! The row of an open session whose machine sleeps, and what asks for a wake. No machine is reached: a wake is recorded.
//! The tabs' tests are beside the side pane's (`side_pane/server_terminal_tests.rs`).
use core::prelude::v1::test;
use std::cell::RefCell;

use gpui_kit::{Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
use nexus_remote::machine::Status as Link;

use crate::cloud::{CloudProgress, CloudState, CloudStep};
use crate::code::cloud_children::tests::machine;
use crate::machines::CloudView;
use crate::workspace::composer::ComposerEvent;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{Auth, View, Workspace};

thread_local! {
    static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Records a wake instead of asking the cloud machines for one.
pub(super) fn asked(machine: &str) -> bool {
    ASKED.with_borrow_mut(|asked| asked.push(machine.to_string()));
    true
}

pub(in crate::workspace) fn take_asked() -> Vec<String> {
    ASKED.take()
}

/// Session `session`'s machine `id`, asleep.
pub(in crate::workspace) fn asleep(id: &str, session: &str) -> CloudView {
    CloudView {
        status: Link::Closed,
        read: false,
        ..machine(id, session, CloudState::Sleeping)
    }
}

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    take_asked();
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    cx.add_window_view(move |window, cx| {
        let source = MachineSource::isolated();
        let gateway = std::sync::Arc::new(gateway);
        let mut workspace = Workspace::with_machine_source(gateway, events, arrivals, false, source, window, cx);
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        workspace.set_cloud_machines(vec![asleep("cm_1", "cs_1")]);
        let mut view = crate::workspace::code_view::new_code_view("cs_1".into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace
    })
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> Option<Bounds<Pixels>> {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector)
}

fn set_machine(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, machine: CloudView) {
    workspace.update(cx, |workspace, cx| {
        workspace.set_cloud_machines(vec![machine]);
        cx.notify();
    });
}

#[gpui_kit::test]
fn opening_typing_and_a_restored_draft_ask_for_no_wake_and_wake_does(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    assert!(drawn(cx, "cloud-asleep-row").is_some());
    // A restored draft and the person's keys reach the window as the same edit.
    workspace.update_in(cx, |workspace, window, cx| {
        let text = workspace.composer.text.clone();
        text.update(cx, |state, cx| state.set_value("half a thought", window, cx));
        workspace.composer.edit(cx, |composer, _| composer.empty = false);
        workspace.on_composer_event(&ComposerEvent::Edited, window, cx);
    });
    let wake = drawn(cx, "cloud-wake").expect("the row stays while the person types");
    assert_eq!(take_asked(), Vec::<String>::new());

    cx.simulate_click(wake.center(), Modifiers::none());
    assert_eq!(take_asked(), ["cm_1"]);
}

#[gpui_kit::test]
fn the_row_gives_way_to_a_wake_and_to_a_message_on_its_way(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let mut waking = asleep("cm_1", "cs_1");
    waking.progress = Some(CloudProgress {
        machine: "cm_1".into(),
        step: CloudStep::Start,
        detail: None,
        error: None,
        code: None,
        wake: false,
    });
    set_machine(&workspace, cx, waking);
    assert!(
        drawn(cx, "cloud-asleep-row").is_none(),
        "the machine's own line shows its step"
    );
    set_machine(&workspace, cx, asleep("cm_1", "cs_1"));
    assert!(drawn(cx, "cloud-asleep-row").is_some());
    workspace.update(cx, |workspace, cx| {
        let place = crate::workspace::cloud_outgoing::Place::Transcript;
        workspace.sending_to_cloud("cs_1", "m_1".into(), "Wake up".into(), None, place, cx);
        cx.notify();
    });
    assert!(drawn(cx, "cloud-asleep-row").is_none(), "the message wakes it");
}

#[gpui_kit::test]
fn an_awake_machines_session_has_no_row(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    set_machine(&workspace, cx, machine("cm_1", "cs_1", CloudState::Ready));
    assert!(drawn(cx, "cloud-asleep-row").is_none());
}
