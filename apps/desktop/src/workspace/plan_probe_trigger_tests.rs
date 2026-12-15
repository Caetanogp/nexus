//! The plans are probed from the events that change what they are read for, not while drawing.

use super::super::{View, Workspace};
use gpui_kit::{Context, Entity, Task, TestAppContext, VisualTestContext, Window};
use serde_json::json;
use std::sync::Arc;

const ID: &str = "plan-probe-thread";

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
    (workspace, cx)
}

/// Lists the session as `machine`'s.
fn list(workspace: &mut Workspace, machine: &str) {
    let thread = serde_json::from_value(json!({
        "id": ID, "projectId": "server-project", "title": "Fixture", "agent": "codex",
        "model": "wide", "permissionMode": "default", "effort": null, "via": "subscription",
        "status": "idle", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
        "contextWindow": null, "createdAt": 0, "updatedAt": 1, "archived": false, "parentThreadId": null,
    }))
    .unwrap();
    let mut session = crate::code::CodeSession::of(thread);
    session.machine = Some(machine.into());
    workspace.code_list.archived = vec![session];
}

fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    list(workspace, "server-a");
    let view = crate::workspace::code_view::new_code_view(ID.into(), window, cx);
    workspace.set_view(View::Code(view), cx);
}

/// Opening a server's session reads that server's plans at once, before any frame draws: this computer's reading goes.
#[gpui_kit::test]
fn opening_a_servers_session_follows_its_host_without_a_frame(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.plan_probe.set_reading(Some(Ok(Vec::new())));
        open(workspace, window, cx);
        assert_eq!(workspace.plan_probe.host(), Some("server-a"), "set_view probed");
        assert!(
            workspace.plan_probe.reading().is_none(),
            "this computer's reading is not the server's"
        );
    });
}

/// The session moving to another machine with no event that probes is met by the working tick.
#[gpui_kit::test]
fn the_working_tick_meets_a_change_no_event_probed(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| open(workspace, window, cx));
    workspace.update(cx, |workspace, _| list(workspace, "server-b"));
    cx.executor().advance_clock(crate::wakeups::UNFOCUSED);
    cx.run_until_parked();
    workspace.update(cx, |workspace, _| {
        assert_eq!(workspace.plan_probe.host(), Some("server-b"), "the tick probed");
    });
}
