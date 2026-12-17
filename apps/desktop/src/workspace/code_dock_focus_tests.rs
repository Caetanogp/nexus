//! The dock's request takes the keys on the events that change it, not when the window draws. The Workspace here is
//! never drawn: its window's root is an empty view.

use super::QUESTION_TOOL;
use crate::code::Block;
use crate::workspace::{View, Workspace, machine_source::MachineSource};
use gpui_kit::{AppContext, Context, Entity, IntoElement, Render, Task, TestAppContext, Window, div};
use serde_json::json;
use std::sync::Arc;

struct Empty;
impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A Workspace, never drawn, on a session whose agent asks one question.
fn fixture(cx: &mut TestAppContext) -> Entity<Workspace> {
    cx.update(gpui_kit::init);
    let (gateway, _events) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let mut entity = None;
    cx.add_window(|window, cx| {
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
            let mut view = crate::workspace::code_view::new_code_view("s1".into(), window, cx);
            view.blocks = vec![Block::Approval {
                request_id: "q1".into(),
                tool: QUESTION_TOOL.into(),
                summary: "Which branch?".into(),
                description: None,
                input: json!({"questions": [{"question": "Which branch?", "options": []}]}),
                suggestions: vec![],
                answer: None,
                moved: false,
                message: None,
            }];
            view.dock.permissions.follow(&view.blocks);
            let pending = view.dock.permissions.current(&view.blocks);
            view.dock.follow(pending, cx);
            workspace.view = View::Code(view);
            workspace
        }));
        Empty
    });
    cx.run_until_parked();
    entity.unwrap()
}

fn dock(workspace: &Workspace) -> &super::Dock {
    match &workspace.view {
        View::Code(view) => &view.dock,
        _ => unreachable!(),
    }
}

/// The transcript landing with a question waiting prepares its fields and gives the card the keys, with no frame.
#[gpui_kit::test]
fn the_transcript_landing_prepares_the_question(cx: &mut TestAppContext) {
    let workspace = fixture(cx);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(dock(workspace).questions_for, None, "nothing ran yet");
        assert!(dock(workspace).refocus, "the card waits for the keys");
    });
    workspace.update(cx, |workspace, cx| workspace.land_code_transcript(None, false, cx));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(dock(workspace).questions_for.as_deref(), Some("q1"));
        assert!(!dock(workspace).refocus, "the card took the keys");
    });
}

/// A question's next step gives the card the keys again, with no frame.
#[gpui_kit::test]
fn a_question_step_gives_the_card_the_keys(cx: &mut TestAppContext) {
    let workspace = fixture(cx);
    workspace.update(cx, |workspace, cx| workspace.land_code_transcript(None, false, cx));
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        workspace.question_step(1, cx);
        assert!(dock(workspace).refocus);
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(!dock(workspace).refocus, "the card took the keys")
    });
}
