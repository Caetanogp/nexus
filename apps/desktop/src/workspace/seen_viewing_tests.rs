//! The notifier hears what the window shows when the view changes, not when the window draws. The Workspace here is
//! never drawn: its window's root is an empty view.

use crate::notify::TOLD;
use crate::workspace::{View, Workspace, machine_source::MachineSource};
use gpui_kit::{AnyWindowHandle, AppContext, Context, Entity, IntoElement, Render, Task, TestAppContext, Window, div};
use std::sync::Arc;

struct Empty;
impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, AnyWindowHandle) {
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
            workspace
        }));
        Empty
    });
    cx.run_until_parked();
    (entity.unwrap(), window.into())
}

fn last_told() -> Option<Option<String>> {
    TOLD.with(|told| told.borrow().last().map(|(_, on_screen)| on_screen.clone()))
}

/// Opening a session tells the notifier it is on screen, and leaving it tells it nothing is, with no frame drawn.
#[gpui_kit::test]
fn a_view_change_tells_the_notifier_without_a_frame(cx: &mut TestAppContext) {
    let (workspace, window) = fixture(cx);
    TOLD.with(|told| told.borrow_mut().clear());
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let view = crate::workspace::code_view::new_code_view("s1".into(), window, cx);
            workspace.set_view(View::Code(view), cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(last_told(), Some(Some("s1".into())));

    workspace.update(cx, |workspace, cx| workspace.set_view(View::Library, cx));
    cx.run_until_parked();
    assert_eq!(last_told(), Some(None));
}
