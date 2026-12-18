//! The rename form's events reach the window: Enter submits the trimmed title, leaving the field cancels, and a form
//! that is no longer the open one changes nothing. A title wider than the field keeps its caret in view.
//! Headless: no Gateway, runner or agent processes.

use super::{RenameEvent, RenameForm, RenameTarget};
use crate::workspace::Workspace;
use crate::workspace::machine_source::MachineSource;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Render, TestAppContext, VisualTestContext, Window, div, px};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    cx.add_window_view(|window, cx| {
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
        workspace
    })
}

#[gpui_kit::test]
fn the_rename_forms_events_reach_the_window(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    // Enter sends the trimmed title.
    let first = workspace.update_in(cx, |workspace, window, cx| {
        workspace.begin_rename("chat-1".into(), "  New title  ".into(), window, cx);
        let open = workspace.rename.as_ref().expect("the form is open");
        assert_eq!(open.target, RenameTarget::ChatRow("chat-1".into()));
        assert!(open.chat_row("chat-1").is_some());
        open.form.clone()
    });
    let sent = Rc::new(RefCell::new(Vec::new()));
    let _heard = cx.update({
        let sent = sent.clone();
        let heard = first.clone();
        move |_, cx| {
            cx.subscribe(&heard, move |_, event: &RenameEvent, _| {
                sent.borrow_mut().push(event.clone())
            })
        }
    });
    let input = first.read_with(cx, |form, _| form.input().clone());
    input.update(cx, |_, cx| {
        cx.emit(InputEvent::PressEnter {
            secondary: false,
            shift: false,
        })
    });
    cx.run_until_parked();
    assert_eq!(
        sent.borrow().as_slice(),
        [RenameEvent::Submit {
            title: "New title".into()
        }]
    );
    // The window closed the form on Submit.
    workspace.update(cx, |workspace, _| assert!(workspace.rename.is_none()));

    // A later rename replaces the earlier one, and the earlier form's Cancel leaves it open.
    let (stale, open) = workspace.update_in(cx, |workspace, window, cx| {
        workspace.begin_rename("chat-2".into(), "Two".into(), window, cx);
        let stale = workspace.rename.as_ref().unwrap().form.clone();
        workspace.begin_rename("chat-3".into(), "Three".into(), window, cx);
        (stale, workspace.rename.as_ref().unwrap().form.clone())
    });
    stale.update(cx, |_, cx| cx.emit(RenameEvent::Cancel));
    cx.run_until_parked();
    workspace.update(cx, |workspace, _| {
        let open = workspace.rename.as_ref().expect("the later form stays");
        assert_eq!(open.target, RenameTarget::ChatRow("chat-3".into()));
    });
    // Its own Cancel closes it.
    open.update(cx, |_, cx| cx.emit(RenameEvent::Cancel));
    cx.run_until_parked();
    workspace.update(cx, |workspace, _| assert!(workspace.rename.is_none()));
}

/// The form in a box as narrow as a sidebar row.
struct Narrow(Entity<RenameForm>);

impl Render for Narrow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(200.)).child(self.0.clone())
    }
}

/// Draws the window. Whether the caret lies inside the field's text box.
fn caret_in_view(input: &Entity<InputState>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let state = input.read(cx);
        let (caret, _) = state.cursor_layout().expect("the field laid out its caret");
        let field = state.input_bounds();
        field.left() <= caret.left() && caret.right() <= field.right()
    })
}

#[gpui_kit::test]
fn a_long_titles_caret_stays_in_view(cx: &mut TestAppContext) {
    const TITLE: &str = "Move the release checklist into the desktop app and the command line";
    cx.update(gpui_kit::init);
    let mut input = None;
    let window = cx.add_window(|window, cx| {
        let form = cx.new(|cx| RenameForm::new(TITLE.into(), window, cx));
        input = Some(form.read(cx).input().clone());
        let narrow = cx.new(|_| Narrow(form));
        gpui_kit::base::Root::new(narrow, window, cx)
    });
    let input = input.expect("the form opened");
    let cx = &mut VisualTestContext::from_window(window.into(), cx);

    // The field opens with the caret at the end of the title.
    assert!(caret_in_view(&input, cx), "on open, at the end");
    cx.simulate_keystrokes("end");
    assert!(caret_in_view(&input, cx), "after End");
    cx.simulate_keystrokes(&["left"; TITLE.len() / 2].join(" "));
    assert_eq!(input.read_with(cx, |state, _| state.cursor()), TITLE.len() / 2);
    assert!(caret_in_view(&input, cx), "in the middle");
    cx.simulate_keystrokes("end");
    assert!(caret_in_view(&input, cx), "back at the end");
}
