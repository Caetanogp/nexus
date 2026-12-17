//! The composer's placeholder follows the view and the turn when the Workspace changes, not when the window draws.
//! The Workspace here is never drawn: its window's root is an empty view.

use crate::workspace::{PLACEHOLDER, View, Workspace, machine_source::MachineSource};
use gpui_kit::{AppContext, Context, Entity, IntoElement, Render, Task, TestAppContext, Window, div};
use std::sync::Arc;

struct Empty;
impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A Workspace, never drawn, on the Chat screen.
fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, gpui_kit::AnyWindowHandle) {
    cx.update(gpui_kit::init);
    let (gateway, _events) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let mut entity = None;
    let window = cx.add_window(|window, cx| {
        entity = Some(cx.new(|cx| {
            let mut workspace = Workspace::with_machine_source(
                Arc::new(gateway),
                events,
                arrivals,
                false,
                MachineSource::isolated(),
                window,
                cx,
            );
            workspace._code_poll = Task::ready(());
            workspace.runner = None;
            workspace
        }));
        Empty
    });
    cx.run_until_parked();
    (entity.expect("the Workspace"), window.into())
}

fn placeholder(workspace: &Entity<Workspace>, cx: &mut TestAppContext) -> String {
    workspace.read_with(cx, |workspace, cx| workspace.composer.state(cx).placeholder.to_string())
}

#[gpui_kit::test]
fn the_placeholder_follows_the_view_without_a_frame(cx: &mut TestAppContext) {
    let (workspace, window) = fixture(cx);
    assert_eq!(placeholder(&workspace, cx), PLACEHOLDER);
    window
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.view = View::Code(crate::workspace::code_view::new_code_view("s1".into(), window, cx));
                cx.notify();
            })
        })
        .expect("the window");
    cx.run_until_parked();
    assert_eq!(placeholder(&workspace, cx), "Reply to the agent");
    workspace.update(cx, |workspace, cx| {
        workspace.suggestion = Some("Try the tests".into());
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(
        placeholder(&workspace, cx),
        "Try the tests",
        "a suggestion takes the place"
    );
    workspace.update(cx, |workspace, cx| {
        workspace.suggestion = None;
        workspace.view = View::Chat;
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(placeholder(&workspace, cx), PLACEHOLDER);
}
