//! A resize closes the cite toolbar from the window's bounds event, not from a frame that compares sizes.

use super::super::{View, Workspace};
use super::Selection;
use gpui_kit::{AppContext as _, Entity, Task, TestAppContext, VisualTestContext, px, size};
use serde_json::json;
use std::sync::Arc;

const ID: &str = "cite-resize-thread";

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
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
            super::super::machine_source::MachineSource::isolated(),
            window,
            cx,
        );
        // No store read: the test lists the session itself.
        workspace._code_poll = Task::ready(());
        workspace
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        let thread = serde_json::from_value(json!({
            "id": ID, "projectId": "project", "title": "Fixture", "agent": "codex",
            "model": "wide", "permissionMode": "default", "effort": null, "via": "subscription",
            "status": "idle", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
            "contextWindow": null, "createdAt": 0, "updatedAt": 1, "archived": false, "parentThreadId": null,
        }))
        .unwrap();
        workspace.code_list.archived = vec![crate::code::CodeSession::of(thread)];
        let view = crate::workspace::code_view::new_code_view(ID.into(), window, cx);
        workspace.set_view(View::Code(view), cx);
        // A passage is selected, so the toolbar shows over it.
        let source = cx.new(|_| ()).entity_id();
        let View::Code(view) = &mut workspace.view else {
            unreachable!()
        };
        view.cite.selected = Some(Selection {
            source,
            text: "a passage".into(),
        });
    });
    (workspace, cx)
}

fn selected(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (bool, bool) {
    workspace.read_with(cx, |workspace, _| {
        let View::Code(view) = &workspace.view else {
            unreachable!()
        };
        (view.cite.selected.is_some(), view.cite.dismissed.is_some())
    })
}

#[gpui_kit::test]
fn a_resize_closes_the_toolbar(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let before = workspace.update_in(cx, |_, window, _| window.viewport_size());
    cx.simulate_resize(size(before.width + px(120.), before.height));
    assert_eq!(
        selected(&workspace, cx),
        (false, true),
        "the resize dismissed the selection"
    );
}

/// The bounds event also comes when the window only moves: the same size keeps the toolbar.
#[gpui_kit::test]
fn the_same_size_keeps_the_toolbar(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let before = workspace.update_in(cx, |_, window, _| window.viewport_size());
    cx.simulate_resize(before);
    assert_eq!(selected(&workspace, cx), (true, false), "a move keeps the selection");
}
