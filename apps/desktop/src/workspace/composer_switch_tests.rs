//! Switching sessions draws the composer at its own height on the first frame: no squash while the new session's area
//! is measured, and no row over the text opening or closing from the last session's.

use crate::workspace::{View, Workspace, machine_source::MachineSource};
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Entity, IntoElement, ParentElement, Pixels, Render, Styled, TestAppContext, VisualTestContext, Window,
    div, point, px,
};
use std::sync::Arc;

/// Draws the composer alone, as the session's dock does.
struct Host(Entity<Workspace>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let composer = self.0.read(cx).composer.element();
        div().w(px(600.)).child(composer)
    }
}

fn workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (host, cx) = cx.add_window_view(|window, cx| {
        let workspace = cx.new(|cx| {
            let mut workspace = Workspace::with_machine_source(
                Arc::new(gateway),
                events,
                arrivals,
                false,
                MachineSource::isolated(),
                window,
                cx,
            );
            workspace.view = View::Code(crate::workspace::code_view::new_code_view(
                "session-a".into(),
                window,
                cx,
            ));
            workspace
        });
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Host(workspace)
    });
    let workspace = host.read_with(cx, |host, _| host.0.clone());
    (workspace, cx)
}

/// Open session `id` as the sidebar does (`Workspace::open_code`): the composer leaves the last one, and a new view.
fn switch(workspace: &Entity<Workspace>, id: &str, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.reset_chat(cx);
        workspace.view = View::Code(crate::workspace::code_view::new_code_view(id.into(), window, cx));
        cx.notify();
    });
}

/// Stack a reply to a passage: a row at the top of the composer's box (`stacked_replies.rs`).
fn stack_reply(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.begin_reply(
            "The brand README is stale.".into(),
            point(px(40.), px(80.)),
            false,
            window,
            cx,
        );
        workspace
            .replies
            .input
            .update(cx, |input, cx| input.set_value("Yes, fix it", window, cx));
        workspace.add_reply(window, cx);
    });
}

/// The composer's height after one frame: the tray over the box (the queues), the box, and the strip under it.
fn drawn_height(cx: &mut VisualTestContext) -> Pixels {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds("composer-stack")
        .expect("the composer is drawn")
        .size
        .height
}

/// The composer's height once its rows have finished opening or closing.
fn settled_height(cx: &mut VisualTestContext) -> Pixels {
    // Row motion runs on the app's clock, which a test moves on.
    drawn_height(cx);
    cx.executor().advance_clock(crate::motion::PANEL * 2);
    drawn_height(cx)
}

#[gpui_kit::test]
fn a_session_switch_draws_each_composer_at_rest_and_a_change_inside_one_still_moves(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    stack_reply(&workspace, cx);
    let with_reply = settled_height(cx);

    switch(&workspace, "session-b", cx);
    let without = drawn_height(cx);
    assert!(
        without < with_reply,
        "session-b has no reply: its composer is short on the first frame, not closing from session-a's \
         ({without:?} against {with_reply:?})"
    );

    switch(&workspace, "session-a", cx);
    assert_eq!(
        drawn_height(cx),
        with_reply,
        "session-a's reply row is open on the first frame"
    );

    // Inside one session a new row still opens over time: on its first frame it has not grown yet.
    switch(&workspace, "session-b", cx);
    assert_eq!(drawn_height(cx), without);
    stack_reply(&workspace, cx);
    assert!(
        drawn_height(cx) < with_reply,
        "a reply added in place opens, it does not jump"
    );
}

#[gpui_kit::test]
fn a_session_switch_keeps_the_measured_pane_so_nothing_is_clamped_on_the_first_frame(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    let limits = |workspace: &Workspace, _: &gpui_kit::App| match &workspace.view {
        View::Code(view) => (
            view.dock.tray_layout.primary_limit(&workspace.code_pane, 0),
            workspace.code_pane.height(),
        ),
        _ => unreachable!("a Code session is open"),
    };
    // Nothing measured yet: nothing is limited by a guess either.
    let (unmeasured, _) = workspace.read_with(cx, limits);
    assert!(unmeasured > 2_000., "an unmeasured pane limits nothing");

    // The session area measured 700px tall.
    workspace.update(cx, |workspace, _| workspace.code_pane.set(700.));
    let settled = workspace.read_with(cx, limits);
    assert_eq!(settled, (350., 700.));

    // Another session's first frame reads the same measure, before its own area is laid out.
    switch(&workspace, "session-b", cx);
    assert_eq!(workspace.read_with(cx, limits), settled);
}
