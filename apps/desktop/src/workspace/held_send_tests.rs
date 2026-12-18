//! A Code send pressed before its session is ready waits in the composer and goes once it is.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::{Blocker, HeldSend, Step, note};
use crate::code::CodeProject;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::runs::Runs;
use crate::workspace::session_keys::tests::session;
use crate::workspace::{Auth, View, Workspace};

type Calls = Arc<Mutex<Vec<(&'static str, Value)>>>;

#[test]
fn a_held_send_waits_then_goes_as_pressed() {
    let mut held = HeldSend::default();
    assert_eq!(held.step(Some("s"), false), Step::Idle);
    held.hold("s".into(), false);
    assert_eq!(held.step(Some("s"), true), Step::Wait);
    assert_eq!(held.step(Some("s"), false), Step::Send { queued: false });
    assert_eq!(held.step(Some("s"), false), Step::Idle, "it goes once");
}

#[test]
fn a_held_send_follows_its_session_and_drops_elsewhere() {
    let mut held = HeldSend::default();
    held.hold("draft-1".into(), true);
    held.renamed("draft-1", "t_1");
    assert_eq!(held.step(Some("t_1"), false), Step::Send { queued: true });
    held.hold("t_1".into(), true);
    assert_eq!(held.step(Some("t_2"), false), Step::Drop);
    assert_eq!(held.step(Some("t_1"), false), Step::Idle);
}

#[test]
fn each_blocker_says_what_the_message_waits_for() {
    for blocker in [
        Blocker::Service,
        Blocker::Attaching,
        Blocker::Uploading,
        Blocker::Starting,
    ] {
        assert!(note(blocker).starts_with("Sends once"), "{blocker:?}");
    }
}

/// A signed-in workspace with one Code session open, whose commands go to `Calls`.
fn workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext, Calls) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let calls: Calls = Arc::default();
    let sent = calls.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        workspace.projects = vec![CodeProject {
            id: "project".into(),
            name: "project".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![session("held")],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
        let runs = Runs::deferred(
            "test-machine",
            Arc::new(move |command, args| {
                sent.lock().unwrap().push((command, args));
                let (send, receive) = futures::channel::oneshot::channel();
                let _ = send.send(Ok(Value::Null));
                receive
            }),
        );
        workspace.code_state.run_fixtures.insert("held".into(), runs);
        let mut view = crate::workspace::code_view::new_code_view("held".into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    (workspace, cx, calls)
}

fn sends(calls: &Calls) -> Vec<Value> {
    calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(name, _)| *name == "wb_send")
        .map(|(_, args)| args.clone())
        .collect()
}

/// Send while an attachment is still read used to do nothing: the person pressed it, and nothing went.
#[gpui_kit::test]
fn send_while_an_attachment_is_read_goes_once_it_is(cx: &mut TestAppContext) {
    let (workspace, cx, calls) = workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .composer
            .text
            .update(cx, |state, cx| state.set_value("look at this", window, cx));
        workspace.composer.edit(cx, |composer, _| {
            composer.empty = false;
            composer.attaching = 1;
        });
        workspace.submit_code("look at this".into(), true, window, cx);
        assert_eq!(
            workspace.composer.state(cx).note.as_ref().map(|note| note.to_string()),
            Some(note(Blocker::Attaching).to_string())
        );
        assert_eq!(workspace.composer.text.read(cx).value().as_ref(), "look at this");
    });
    cx.run_until_parked();
    assert!(sends(&calls).is_empty(), "nothing goes while it is read");

    workspace.update_in(cx, |workspace, _, cx| {
        workspace.composer.edit(cx, |composer, _| composer.attaching = 0);
        workspace.held_send_attached(false, cx);
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while sends(&calls).is_empty() {
        cx.run_until_parked();
        assert!(Instant::now() < deadline, "the held send never went");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut sent = sends(&calls);
    let id = sent[0].as_object_mut().and_then(|send| send.remove("messageId"));
    assert!(
        id.as_ref().and_then(Value::as_str).is_some_and(|id| !id.is_empty()),
        "the send has an id: {id:?}"
    );
    assert_eq!(
        sent,
        [json!({ "threadId": "held", "text": "look at this", "images": [], "files": [], "queued": true })]
    );
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.composer.text.read(cx).value().as_ref(), "");
        assert_eq!(workspace.composer.state(cx).note, None);
    });
}

/// An attachment that failed keeps the message in the composer under its note: nothing goes on its own.
#[gpui_kit::test]
fn a_failed_attachment_drops_the_held_send(cx: &mut TestAppContext) {
    let (workspace, cx, calls) = workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .composer
            .text
            .update(cx, |state, cx| state.set_value("look at this", window, cx));
        workspace.composer.edit(cx, |composer, _| {
            composer.empty = false;
            composer.attaching = 1;
        });
        workspace.submit_code("look at this".into(), true, window, cx);
        workspace.composer.edit(cx, |composer, _| composer.attaching = 0);
        workspace.held_send_attached(true, cx);
        workspace.held_send_check(cx);
    });
    cx.run_until_parked();
    assert!(sends(&calls).is_empty());
}
