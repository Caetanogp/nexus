//! A session that arrives under the pointer in the drawn sidebar waits until the pointer leaves.

use super::Workspace;
use crate::code::{CodeProject, CodeSession};
use gpui_kit::{Entity, Modifiers, Pixels, Task, TestAppContext, VisualTestContext, point, px};

fn session(id: &str, updated_at: i64) -> CodeSession {
    let summary = serde_json::from_value(serde_json::json!({
        "id": id, "projectId": "p", "title": format!("Session {id}"), "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
        "nexusSessions": [], "contextTokens": null, "contextWindow": null,
        "createdAt": 0, "updatedAt": updated_at, "archived": false
    }))
    .unwrap();
    CodeSession::of(summary)
}

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            crate::workspace::machine_source::MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace
    });
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace.view = crate::workspace::View::Chat;
        workspace.projects = vec![CodeProject {
            id: "p".into(),
            name: "Gateway".into(),
            branch: Some("main".into()),
            pinned: false,
            remotes: vec![],
            machine: None,
            added_at: 0,
            sessions: vec![session("a", 3), session("b", 2), session("c", 1)],
            empty_workspace: false,
        }];
        cx.notify();
    });
    cx.run_until_parked();
    (workspace, cx)
}

/// Draws again once every move is over.
fn settle(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(crate::motion::UI_LONG * 3);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn selector(id: &str) -> &'static str {
    Box::leak(format!("session-drag-{id}").into_boxed_str())
}

/// The rows of `ids` drawn now, top to bottom.
fn drawn(cx: &mut VisualTestContext, ids: &[&'static str]) -> Vec<&'static str> {
    let mut rows: Vec<(Pixels, &'static str)> = ids
        .iter()
        .filter_map(|id| cx.debug_bounds(selector(id)).map(|bounds| (bounds.top(), *id)))
        .collect();
    rows.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    rows.into_iter().map(|(_, id)| id).collect()
}

#[gpui_kit::test]
fn a_session_that_arrives_under_the_pointer_waits_until_the_pointer_leaves(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let row = cx.debug_bounds(selector("a")).expect("a is drawn");
    cx.simulate_mouse_move(row.center(), None, Modifiers::default());
    workspace.update_in(cx, |workspace, _, cx| {
        let mut d = session("d", 4);
        d.acted_at = 4;
        workspace.projects[0].sessions.insert(0, d);
        cx.notify();
    });
    settle(cx);
    assert_eq!(
        drawn(cx, &["a", "b", "c", "d"]),
        ["a", "b", "c"],
        "the new session waits while the pointer is on the list"
    );

    cx.simulate_mouse_move(
        point(row.right() + px(400.), row.center().y),
        None,
        Modifiers::default(),
    );
    settle(cx);
    assert_eq!(
        drawn(cx, &["a", "b", "c", "d"]),
        ["d", "a", "b", "c"],
        "it shows once the pointer leaves"
    );
}
