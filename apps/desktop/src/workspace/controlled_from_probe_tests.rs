//! The open session is asked who controlled it from the events that change what it asks about, not while drawing.

use super::super::{View, Workspace, runs::Runs};
use super::{ASK_GAP, state};
use futures::channel::oneshot;
use gpui_kit::{Context, Entity, Task, TestAppContext, VisualTestContext, Window};
use serde_json::json;
use std::sync::{Arc, Mutex};

const ID: &str = "controlled-from-thread";

/// The `wb_control_recent` calls the session's workbench got.
#[derive(Default, Clone)]
struct Asks(Arc<Mutex<usize>>);

impl Asks {
    fn runs(&self) -> Runs {
        let asks = self.clone();
        Runs::deferred(
            "controlled-from-fixture",
            Arc::new(move |name, _| {
                let (send, receive) = oneshot::channel();
                if name == "wb_control_recent" {
                    *asks.0.lock().unwrap() += 1;
                }
                drop(send.send(Ok(serde_json::Value::Null)));
                receive
            }),
        )
    }

    fn count(&self) -> usize {
        *self.0.lock().unwrap()
    }
}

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

/// Lists the session, at `updated`, as this computer's.
fn list(workspace: &mut Workspace, updated: i64) {
    let thread = serde_json::from_value(json!({
        "id": ID, "projectId": "local-project", "title": "Fixture", "agent": "codex",
        "model": "wide", "permissionMode": "default", "effort": null, "via": "subscription",
        "status": "idle", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
        "contextWindow": null, "createdAt": 0, "updatedAt": updated, "archived": false, "parentThreadId": null,
    }))
    .unwrap();
    workspace.code_list.archived = vec![crate::code::CodeSession::of(thread)];
}

fn open(workspace: &mut Workspace, asks: &Asks, window: &mut Window, cx: &mut Context<Workspace>) {
    workspace.code_state.run_fixtures.insert(ID.into(), asks.runs());
    list(workspace, 1);
    let view = crate::workspace::code_view::new_code_view(ID.into(), window, cx);
    workspace.set_view(View::Code(view), cx);
}

/// Opening the session asks at once, before any frame draws.
#[gpui_kit::test]
fn opening_the_session_asks_without_a_frame(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let asks = Asks::default();
    workspace.update_in(cx, |workspace, window, cx| {
        open(workspace, &asks, window, cx);
        assert_eq!(state(workspace).asked_about(), Some((ID, 1)), "set_view asked");
    });
    cx.run_until_parked();
    assert_eq!(asks.count(), 1);
}

/// A change a moment after the last ask is asked about once the gap passed, by the state's own timer.
#[gpui_kit::test]
fn a_change_within_the_gap_is_asked_when_it_passes(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let asks = Asks::default();
    workspace.update_in(cx, |workspace, window, cx| open(workspace, &asks, window, cx));
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        list(workspace, 2);
        workspace.probe_controlled_from(cx);
        assert_eq!(state(workspace).asked_about(), Some((ID, 1)), "within the gap: not yet");
    });
    // The gap is measured on the real clock (`Instant`), the timer on GPUI's.
    std::thread::sleep(ASK_GAP);
    cx.executor().advance_clock(ASK_GAP);
    cx.run_until_parked();
    workspace.update(cx, |workspace, _| {
        assert_eq!(
            state(workspace).asked_about(),
            Some((ID, 2)),
            "the gap passed: asked again"
        );
    });
    assert_eq!(asks.count(), 2);
}
