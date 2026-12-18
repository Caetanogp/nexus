//! A cloud session's machine takes a while to come up: nothing else in the window waits for it.
use core::prelude::v1::test;
use std::sync::Arc;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use nexus_workbench::event::WbEvent;

use super::Starting;
use crate::code::Transcript;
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
        since: std::time::Instant::now(),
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

/// It said "Nothing in this session yet" to a person who came back before the machine recorded the message.
#[gpui_kit::test]
fn a_session_made_meanwhile_opens_with_its_first_message(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, draft) = pending(cx);
    let since = workspace.update_in(cx, |workspace, window, cx| {
        let since = workspace.cloud_ui.starts.iter().next().expect("a start").since;
        workspace.open_new_code(window, cx);
        since
    });
    created(&workspace, &draft, "t_1", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        for _ in 0..2 {
            workspace.open_new_code(window, cx);
            workspace.open_cloud_session("t_1", window, cx);
            let view = open(workspace);
            assert_eq!(view.id, "t_1");
            assert_eq!(view.pending.as_ref().expect("its message").new.text, "Fix the login");
            assert_eq!(view.working_since, Some(since), "its clock goes on");
            // The machine answers before it recorded anything.
            workspace.land_code_transcript(Some(Ok((Some(Transcript::of(vec![])), None))), false, cx);
            assert!(open(workspace).pending.is_some(), "the message stays");
        }
        let message = WbEvent::User {
            text: "Fix the login".into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        };
        workspace.land_code_transcript(Some(Ok((Some(Transcript::of(vec![(1, 0, message)])), None))), false, cx);
        assert!(
            open(workspace).pending.is_none(),
            "the session's own message took its place"
        );
        workspace.open_new_code(window, cx);
        workspace.open_cloud_session("t_1", window, cx);
        assert!(
            open(workspace).pending.is_none(),
            "nothing is kept once it was recorded"
        );
    });
}

/// The row left the sidebar while the pointer was on it, and slid back in once the pointer went to the session.
#[gpui_kit::test]
fn a_starting_row_stays_under_the_pointer_when_its_session_opens(cx: &mut TestAppContext) {
    use crate::code::cloud_children::tests as fixtures;
    const REPO: &str = "https://github.com/acme/web";
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, draft) = pending(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let mut one = workspace.cloud_ui.starts.take(&draft).expect("a start");
        one.start.repo = REPO.into();
        one.start.run = crate::cloud::run_of(REPO).answered("cs_1");
        workspace.cloud_ui.starts.add(one);
        let mut machine = fixtures::machine("cm_1", "cs_1", crate::cloud::CloudState::Creating);
        machine.info.repo = Some(REPO.into());
        workspace.set_cloud_machines(vec![machine]);
        workspace.projects = vec![crate::code::CodeProject {
            id: "web".into(),
            name: "web".into(),
            branch: None,
            pinned: false,
            remotes: vec![REPO.into()],
            sessions: vec![fixtures::session("here", "web", None)],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
        workspace.open_new_code(window, cx);
    });
    let at = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("code-cs_1-title")
    };
    let closed = at(cx).expect("its row");
    cx.simulate_click(closed.center(), gpui_kit::Modifiers::none());
    // Its title gives room to the button that hovering shows: the place is what counts.
    assert_eq!(
        at(cx).map(|row| row.origin),
        Some(closed.origin),
        "it stays in its place"
    );
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(open(workspace).id, draft, "its session is open");
        let row = fixtures::session("cs_1", "web", None);
        let row = crate::code::CodeSession {
            machine: Some("cm_1".into()),
            ..row
        };
        assert!(workspace.session_open(&row), "and its row is the selected one");
    });
}
