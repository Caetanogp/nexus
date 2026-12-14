//! Headless checks for archived projects in the sidebar's "Archived" group.

use super::super::Workspace;
use super::super::folder_motion;
use crate::code::ArchivedProject;
use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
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
        workspace.sidebar.edit(cx, |sidebar, _| sidebar.archived_open = true);
        workspace.sidebar.edit(cx, |sidebar, _| {
            sidebar.archived_fold_motion = folder_motion::Transition::settled(1.)
        });
        workspace
            .chat_sessions
            .edit(cx, |sessions| sessions.set_archived(Ok(Vec::new())));
    });
    (workspace, cx)
}

#[gpui_kit::test]
fn an_archived_project_waits_in_the_archive_with_unarchive(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("archived-project").is_none(),
        "no archived project, no row"
    );

    workspace.update_in(cx, |workspace, _, cx| {
        workspace.code_list.archived_projects = vec![ArchivedProject {
            id: "p-web".into(),
            name: "web".into(),
        }];
        cx.notify();
    });
    cx.run_until_parked();
    let row = cx
        .debug_bounds("archived-project")
        .expect("the archived project has a row");
    let button = cx
        .debug_bounds("archived-project-unarchive")
        .expect("the row offers Unarchive project");
    assert!(row.contains(&button.center()), "Unarchive sits on the project's row");

    // With no runner here, the click reaches `update_project`, which says the sessions are read-only.
    cx.simulate_click(button.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert!(
            workspace.composer.state(cx).note.is_some(),
            "the click asked to unarchive the project"
        );
    });
}

#[gpui_kit::test]
fn an_archived_project_is_deleted_after_its_row_asks(cx: &mut TestAppContext) {
    use crate::workspace::runs::{Runs, Source};
    use std::sync::{Arc, Mutex};

    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let calls: Arc<Mutex<Vec<(&'static str, serde_json::Value)>>> = Arc::default();
    let runs = {
        let calls = calls.clone();
        Runs::deferred_source(
            Source::Local {
                data: "fixture-store".into(),
                scope: "fixture-org".into(),
            },
            Arc::new(move |name, args| {
                calls.lock().unwrap().push((name, args));
                let (send, receive) = futures::channel::oneshot::channel();
                drop(send.send(Ok(serde_json::Value::Null)));
                receive
            }),
        )
    };
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.code_state.run_fixtures.insert("p-web".into(), runs);
        workspace.code_list.archived_projects = vec![ArchivedProject {
            id: "p-web".into(),
            name: "web".into(),
        }];
        cx.notify();
    });
    cx.run_until_parked();

    let trash = cx
        .debug_bounds("archived-project-delete")
        .expect("the row offers Delete project");
    cx.simulate_click(trash.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("project-delete").is_some(), "the row asks first");
    assert!(calls.lock().unwrap().is_empty(), "nothing is deleted before the answer");

    // Cancel puts the row back, and deletes nothing.
    let cancel = cx.debug_bounds("project-delete-cancel").expect("Cancel");
    cx.simulate_click(cancel.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("project-delete").is_none());
    assert!(cx.debug_bounds("archived-project").is_some());
    assert!(calls.lock().unwrap().is_empty());

    let trash = cx
        .debug_bounds("archived-project-delete")
        .expect("Delete project again");
    cx.simulate_click(trash.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    let delete = cx.debug_bounds("project-delete-confirm").expect("Delete");
    cx.simulate_click(delete.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    let calls = calls.lock().unwrap().clone();
    let removes: Vec<_> = calls.iter().filter(|(name, _)| *name == "wb_project_remove").collect();
    assert_eq!(
        removes.len(),
        1,
        "one remove for the one computer that has it: {calls:?}"
    );
    assert_eq!(removes[0].1, serde_json::json!({ "projectId": "p-web" }));
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(workspace.sidebar.state(cx).project_delete, None)
    });
}
