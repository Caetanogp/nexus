//! Queued commands run when the turn ends, not when the window draws. The Workspace here is never drawn: its window's
//! root is an empty view.

use crate::code::{CodeProject, CodeSession, Status};
use crate::workspace::{View, Workspace, machine_source::MachineSource};
use gpui_kit::{AppContext, Context, Entity, IntoElement, Render, Task, TestAppContext, Window, div};
use std::sync::Arc;

struct Empty;
impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn session() -> CodeSession {
    let summary = serde_json::from_value(serde_json::json!({
        "id": "s1", "projectId": "p", "title": "s1", "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
        "nexusSessions": [], "contextTokens": 50000, "contextWindow": 200000,
        "createdAt": 0, "updatedAt": 1, "archived": false
    }))
    .unwrap();
    let mut session = CodeSession::of(summary);
    session.status = Status::NeedsYou;
    session.compact = true;
    session
}

/// A Workspace, never drawn, on session `s1`, whose turn waits for the person, with `/context` and `/compact` queued.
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
            workspace.projects = vec![CodeProject {
                id: "p".into(),
                name: "docs".into(),
                branch: None,
                pinned: false,
                remotes: Vec::new(),
                sessions: vec![session()],
                machine: None,
                added_at: 0,
                empty_workspace: false,
            }];
            workspace.view = View::Code(crate::workspace::code_view::new_code_view("s1".into(), window, cx));
            for text in ["/context", "/compact keep tests"] {
                assert!(workspace.slash_submit(text, window, cx));
            }
            assert_eq!(queued(&workspace), 2, "both wait for the turn");
            workspace
        }));
        Empty
    });
    cx.run_until_parked();
    entity.unwrap()
}

fn queued(workspace: &Workspace) -> usize {
    match &workspace.view {
        View::Code(view) => view.dock.commands.len(),
        _ => 0,
    }
}

/// Nothing runs while the turn is open, however often the window would have drawn.
#[gpui_kit::test]
fn an_open_turn_keeps_the_queue(cx: &mut TestAppContext) {
    let workspace = fixture(cx);
    workspace.update(cx, |workspace, cx| workspace.settle_due_command(cx));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| assert_eq!(queued(workspace), 2));
}

/// The turn ends: the first command runs with no frame drawn, then the next, one at a time.
#[gpui_kit::test]
fn the_turn_ending_runs_the_queue_without_a_frame(cx: &mut TestAppContext) {
    let workspace = fixture(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.projects[0].sessions[0].status = Status::Idle;
        workspace.settle_due_command(cx);
        assert_eq!(queued(workspace), 2, "it runs after this update, not inside it");
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| assert_eq!(queued(workspace), 0, "both ran"));
}

/// The Code list's read landing is what ends a turn here: it runs the queue. This read finds no store, so the session
/// is no longer listed as waiting.
#[gpui_kit::test]
fn the_code_list_landing_runs_the_queue(cx: &mut TestAppContext) {
    let workspace = fixture(cx);
    workspace.update(cx, |workspace, cx| workspace.refresh_code_overview(cx));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.code_list.loaded, "the read landed");
        assert_eq!(queued(workspace), 0, "the landing ran the queue");
    });
}

#[gpui_kit::test]
fn compaction_holds_later_commands_even_before_the_running_status_arrives(cx: &mut TestAppContext) {
    let workspace = fixture(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.projects[0].sessions[0].status = Status::Idle;
        let View::Code(view) = &mut workspace.view else {
            unreachable!()
        };
        assert!(view.compaction.begin(None));
        workspace.composer.set_note(Some(super::NATIVE_BUSY.into()), cx);
        workspace.clear_slash_refusal(false, cx);
        assert!(workspace.composer.state(cx).note.is_some());
        assert!(!workspace.command_due());
        let View::Code(view) = &mut workspace.view else {
            unreachable!()
        };
        view.compaction.finish(Ok(()));
        workspace.clear_slash_refusal(false, cx);
        assert!(workspace.command_due());
        assert!(workspace.composer.state(cx).note.is_none());
    });
}

#[gpui_kit::test]
fn editing_clears_only_the_stale_command_refusal(cx: &mut TestAppContext) {
    let workspace = fixture(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.composer.set_note(Some(super::COMPACT_UNAVAILABLE.into()), cx);
        workspace.clear_slash_refusal(true, cx);
        assert!(workspace.composer.state(cx).note.is_none());
        workspace.composer.set_note(Some("Upload failed".into()), cx);
        workspace.clear_slash_refusal(true, cx);
        assert_eq!(workspace.composer.state(cx).note.as_deref(), Some("Upload failed"));
    });
}
