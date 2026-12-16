//! The bulk delete's rules, and the whole path through the drawn sidebar: one confirmation, then every picked session
//! goes through the runner with `discardUncommitted`, and one notice answers for them all. Headless.

use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use gpui_kit::{Entity, Modifiers, MouseButton, Task, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::{Deleted, batch_notice, brought_back, confirm_lines};
use crate::code::{CodeProject, CodeSession};
use crate::workspace::overlay::Overlay;
use crate::workspace::runs::{Runs, Source};
use crate::workspace::session_menu::{MenuPage, SessionMenu};
use crate::workspace::{View, Workspace};

fn deleted(id: &str, cloud: bool, answer: Result<Option<&str>, &str>) -> Deleted {
    Deleted {
        id: id.into(),
        title: format!("Session {id}"),
        machine: cloud.then(|| format!("cm_{id}")),
        answer: answer.map(|left| left.map(String::from)).map_err(String::from),
    }
}

#[test]
fn the_confirmation_says_the_worktrees_go_with_their_changes() {
    let (what, worktrees) = confirm_lines(3, 2, 0);
    assert!(what.contains("stay on GitHub"), "{what}");
    assert_eq!(
        worktrees.as_deref(),
        Some("2 worktrees are removed too, with any uncommitted changes.")
    );
    assert_eq!(
        confirm_lines(1, 1, 0).1.as_deref(),
        Some("Its worktree is removed too, with any uncommitted changes.")
    );
    assert_eq!(confirm_lines(4, 0, 0).1, None, "no worktree, nothing to say");
    assert!(confirm_lines(1, 0, 1).0.contains("its cloud machine go away"));
    assert!(confirm_lines(4, 0, 1).0.contains("and 1 cloud machine go away"));
    assert!(confirm_lines(4, 0, 3).0.contains("and 3 cloud machines go away"));
}

#[test]
fn a_batch_that_all_went_says_so_once() {
    let done: Vec<Deleted> = ["a", "b", "c"].iter().map(|id| deleted(id, false, Ok(None))).collect();
    assert_eq!(batch_notice(&done), ("Deleted 3 sessions.".into(), false));
    assert!(brought_back(&done).is_empty());
    // A single one keeps the row Delete's words.
    assert_eq!(
        batch_notice(&done[..1]).0,
        crate::workspace::row_exit::deleted_text("Session a")
    );
}

#[test]
fn a_batch_with_failures_lists_them_and_brings_back_only_their_local_rows() {
    let done = vec![
        deleted("a", false, Ok(None)),
        deleted("b", false, Err("busy")),
        deleted("c", true, Err("offline")),
        deleted(
            "d",
            false,
            Ok(Some("The session is deleted. Its folder /w/d is still there.")),
        ),
    ];
    let (text, failed) = batch_notice(&done);
    assert!(failed);
    assert_eq!(
        text,
        "Deleted 2 of 4 sessions. Couldn\u{2019}t delete \u{201c}Session b\u{201d} (busy); \u{201c}Session c\u{201d} \
         (offline). \u{201c}Session d\u{201d}: Its folder /w/d is still there."
    );
    assert_eq!(brought_back(&done), ["b"], "a cloud row comes back with its machine");
    let none = vec![deleted("a", false, Err("x")), deleted("b", false, Err("y"))];
    assert!(batch_notice(&none).0.starts_with("Couldn\u{2019}t delete 2 sessions: "));
}

/// The deletes asked for: each answers as a host with dirty worktrees does.
#[derive(Clone, Default)]
struct Host {
    deletes: Arc<Mutex<Vec<Value>>>,
}

impl Host {
    fn runs(&self) -> Runs {
        let deletes = self.deletes.clone();
        Runs::deferred_source(
            Source::Local {
                data: "fixture-store".into(),
                scope: "fixture-org".into(),
            },
            Arc::new(move |name, args| {
                let (send, receive) = oneshot::channel();
                let answer = if name != "wb_thread_delete" {
                    Err("Not in this fixture".to_string())
                } else if args["discardUncommitted"] == json!(true) {
                    Ok(Value::Null)
                } else {
                    // Every worktree has uncommitted changes: without the discard, the host asks.
                    Err(nexus_workbench::api::WORKTREE_DELETE_CONFIRMATION_REQUIRED.to_string())
                };
                if name == "wb_thread_delete" {
                    deletes.lock().unwrap().push(args);
                }
                let _ = send.send(answer);
                receive
            }),
        )
    }
}

fn session(id: &str, updated_at: i64) -> CodeSession {
    let summary = serde_json::from_value(json!({
        "id": id, "projectId": "p", "title": format!("Session {id}"), "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
        "nexusSessions": [], "contextTokens": null, "contextWindow": null,
        "createdAt": 0, "updatedAt": updated_at, "archived": false
    }))
    .unwrap();
    let mut session = CodeSession::of(summary);
    session.has_worktree = true;
    session
}

fn fixture<'a>(cx: &'a mut TestAppContext, host: &Host) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(gpui_kit::init);
    cx.update(|cx| cx.set_reduce_motion(true));
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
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
        workspace.view = View::Chat;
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
        for id in ["a", "b", "c"] {
            workspace.code_state.run_fixtures.insert(id.into(), host.runs());
        }
        cx.notify();
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn press(cx: &mut VisualTestContext, selector: &'static str) {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

fn notice(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.notices.read(cx).current().map(|notice| notice.text.clone())
    })
}

#[gpui_kit::test]
fn a_bulk_delete_of_dirty_sessions_asks_once_and_discards_their_changes(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let host = Host::default();
    let (workspace, cx) = fixture(cx, &host);
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.open_overlay(Overlay::SessionMenu(SessionMenu {
            id: "a".into(),
            page: MenuPage::Main,
            in_title: false,
        }));
        cx.notify();
    });
    cx.run_until_parked();
    press(cx, "session-select-a");
    press(cx, "code-b-title");
    press(cx, "code-c-title");
    press(cx, "bulk-more");
    press(cx, "bulk-delete");
    assert!(cx.debug_bounds("bulk-delete-it").is_some(), "the one confirmation");
    press(cx, "bulk-delete-it");

    let deletes = host.deletes.lock().unwrap().clone();
    let mut ids: Vec<&str> = deletes.iter().filter_map(|args| args["threadId"].as_str()).collect();
    ids.sort();
    assert_eq!(ids, ["a", "b", "c"], "one delete each, none asked again");
    for args in &deletes {
        assert_eq!(args["discardUncommitted"], json!(true), "{args}");
        assert_eq!(args["offerDiscardUncommitted"], json!(false), "{args}");
    }
    assert_eq!(notice(&workspace, cx).as_deref(), Some("Deleted 3 sessions."));
}
