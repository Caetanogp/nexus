//! A cloud session's machine takes a while to come up: nothing else in the window waits for it.
use core::prelude::v1::test;
use std::sync::Arc;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use super::Starting;
use crate::code_run::CodeEvent;
use crate::project_groups::Home;
use crate::workspace::cloud_view::start_failure_tests::pending;
use crate::workspace::{View, Workspace};

/// A project whose sessions start here: its runner takes every call.
fn project_here(workspace: &mut Workspace) {
    let runs = crate::workspace::runs::Runs::deferred(
        "test-machine",
        Arc::new(|_, _| {
            let (send, receive) = futures::channel::oneshot::channel();
            send.send(Ok(serde_json::Value::Null))
                .expect("the call waits for its answer");
            receive
        }),
    );
    workspace.code_state.run_fixtures.insert("here".into(), runs);
}

/// Another cloud start, its view closed.
fn another(workspace: &mut Workspace, draft: &str, home: Option<Home>) {
    let first = workspace.cloud_ui.starts.iter().next().expect("a start");
    let mut start = first.start.clone();
    start.request_id = format!("req-{draft}");
    start.waiting = Default::default();
    start.run = crate::cloud::run_of("acme/web");
    workspace.cloud_ui.starts.add(Starting {
        draft: draft.into(),
        start,
        home,
        failed: None,
    });
}

fn open(workspace: &Workspace) -> &crate::workspace::code_view::CodeView {
    let View::Code(view) = &workspace.view else {
        panic!("a session is open");
    };
    view
}

fn row(cx: &mut VisualTestContext, draft: &str) -> bool {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let selector: &'static str = format!("code-{draft}-title").leak();
    cx.debug_bounds(selector).is_some()
}

fn created(workspace: &Entity<Workspace>, draft: &str, id: &str, cx: &mut VisualTestContext) {
    let event = CodeEvent::Created {
        draft: draft.into(),
        id: id.into(),
    };
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.waits_for(&event, cx), "this window started it");
        workspace.on_code_events(vec![event], window, cx);
    });
}

/// It said "The last session is still starting." until the cloud machine was up.
#[gpui_kit::test]
fn a_session_starts_here_while_a_cloud_one_starts(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, cloud) = pending(cx);
    let here = workspace.update_in(cx, |workspace, window, cx| {
        project_here(workspace);
        workspace.open_new_code(window, cx);
        workspace.cloud_ui.on = false;
        workspace.code_form.plain = false;
        workspace.code_form.project = Some("here".into());
        workspace.submit_code("Fix it here".into(), false, window, cx);
        assert_eq!(workspace.composer.state(cx).note, None);
        let view = open(workspace);
        let new = &view.pending.as_ref().expect("it starts").new;
        assert_eq!((new.text.as_str(), new.project_id.as_str()), ("Fix it here", "here"));
        view.id.clone()
    });
    assert!(row(cx, &cloud), "the cloud one keeps its row");
    created(&workspace, &cloud, "t_cloud", cx);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            open(workspace).id,
            here,
            "the cloud one's answer leaves this view alone"
        );
    });
    created(&workspace, &here, "t_here", cx);
    workspace.read_with(cx, |workspace, _| assert_eq!(open(workspace).id, "t_here"));
}

#[gpui_kit::test]
fn a_starting_session_opens_again_with_its_waiting_messages(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, draft) = pending(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_new_code(window, cx);
        workspace.open_cloud_session(&draft, window, cx);
        let view = open(workspace);
        assert_eq!(view.id, draft);
        assert_eq!(view.pending.as_ref().unwrap().new.text, "Fix the login");
        let texts = workspace.starting_cloud().expect("it still starts").waiting.texts();
        assert_eq!(texts.len(), 1);
        // One more goes behind them.
        workspace.submit_code("And the docs".into(), false, window, cx);
        assert_eq!(workspace.starting_cloud().unwrap().waiting.texts().len(), 2);
    });
    created(&workspace, &draft, "t_1", cx);
    workspace.read_with(cx, |workspace, _| assert_eq!(open(workspace).id, "t_1"));
}

#[gpui_kit::test]
fn each_cloud_start_takes_its_own_answer(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, first) = pending(cx);
    let plain = workspace.update_in(cx, |workspace, _, cx| {
        let plain = workspace.groups.groups.add("Errands", 1).expect("a project");
        another(workspace, "draft-second", Some(Home::Plain(plain.clone())));
        another(workspace, "draft-third", None);
        cx.notify();
        plain
    });
    for draft in [first.as_str(), "draft-second", "draft-third"] {
        assert!(row(cx, draft), "{draft} has its row");
    }
    created(&workspace, "draft-second", "t_2", cx);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.groups.groups.home_of("t_2"), Some(Home::Plain(plain)));
    });
    workspace.update_in(cx, |workspace, window, cx| {
        let failed = CodeEvent::StartFailed {
            draft: first.clone(),
            error: "No room.".into(),
        };
        workspace.on_code_events(vec![failed], window, cx);
        assert!(open(workspace).pending.as_ref().unwrap().failed.is_some());
        assert!(workspace.cloud_ui.starts.going("draft-third"), "it still starts");
    });
    assert!(row(cx, "draft-third"));
    // Another session opens: the failed one keeps its row, and Try again and Edit in it.
    workspace.update_in(cx, |workspace, window, cx| workspace.open_new_code(window, cx));
    assert!(row(cx, &first));
}
