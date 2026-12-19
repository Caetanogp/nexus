//! A message sent to a session whose cloud machine is starting back up shows until the machine takes it: in the
//! transcript with one check when it starts the next turn, else in the queue.
use core::prelude::v1::test;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use super::Place;
use crate::cloud::CloudState;
use crate::code::cloud_children::tests;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{Auth, View, Workspace};

/// Session `cs_1` open, on cloud machine `cm_1` that is starting back up.
fn starting_machine(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    starting_machine_for(cx, "cs_1")
}

/// [`starting_machine`] with session `session`. Sends to one session go in order across the tests run at once
/// (`outbox.rs`): a test that leaves a send unanswered has a session of its own.
fn starting_machine_for<'a>(
    cx: &'a mut TestAppContext,
    session: &'static str,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        workspace.set_cloud_machines(vec![tests::machine("cm_1", session, CloudState::Starting)]);
        let mut view = crate::workspace::code_view::new_code_view(session.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector).is_some()
}

#[gpui_kit::test]
fn a_message_to_a_starting_machine_waits_in_the_queue(cx: &mut TestAppContext) {
    let (workspace, cx) = starting_machine(cx);
    workspace.update(cx, |workspace, cx| {
        // Before, only a sleeping machine was marked: a starting one showed the message nowhere.
        workspace.sending_to_cloud("cs_1", cx);
        assert!(
            workspace.cloud_delivering("cs_1"),
            "the session shows its message on its way"
        );
        workspace.cloud_ui.outgoing.sent(
            "cs_1",
            "m_1".into(),
            "Pick this up after the restart".into(),
            None,
            Place::Queue,
        );
        cx.notify();
    });
    assert!(drawn(cx, "on-queue-outgoing-0"), "the message waits in the queue");
    workspace.update(cx, |workspace, cx| {
        workspace.cloud_ui.outgoing.answered("cs_1", "m_1");
        cx.notify();
    });
    assert!(
        !drawn(cx, "on-queue-outgoing-0"),
        "taken by the machine, it leaves the queue"
    );
}

/// The design's "Sent" board: the message that starts the next turn goes into the transcript at once with one check,
/// not into the queue. One sent behind it waits on the composer.
#[gpui_kit::test]
fn the_message_that_starts_the_turn_shows_in_the_transcript_with_one_check(cx: &mut TestAppContext) {
    let (workspace, cx) = starting_machine(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    workspace.update(cx, |workspace, cx| {
        workspace.sending_to_cloud("cs_1", cx);
        let place = workspace.cloud_ui.outgoing.place_for("cs_1", workspace.code_running());
        assert_eq!(place, Place::Transcript, "nothing runs and nothing is ahead of it");
        workspace.cloud_ui.outgoing.sent(
            "cs_1",
            "m_1".into(),
            "Find why the login test fails".into(),
            Some(-1),
            place,
        );
        cx.notify();
    });
    assert!(drawn(cx, "outgoing-message-0"), "in the transcript");
    assert!(drawn(cx, "waiting-receipt"), "with its one check");
    assert!(!drawn(cx, "on-queue-outgoing-0"), "not in the queue");

    workspace.update(cx, |workspace, cx| {
        let place = workspace.cloud_ui.outgoing.place_for("cs_1", false);
        assert_eq!(place, Place::Queue, "the first is still on its way");
        workspace
            .cloud_ui
            .outgoing
            .sent("cs_1", "m_2".into(), "Then add a test for it".into(), Some(-1), place);
        cx.notify();
    });
    assert!(drawn(cx, "outgoing-message-0"));
    assert!(drawn(cx, "on-queue-outgoing-0"), "the second waits on the composer");
    assert!(!drawn(cx, "outgoing-message-1"));

    // The machine's log has the first message now: its own message takes the bubble's place.
    workspace.update(cx, |workspace, cx| {
        if let View::Code(view) = &mut workspace.view {
            view.blocks.push(crate::code::Block::User {
                seq: 0,
                at: 0,
                text: "Find why the login test fails".into(),
                from: None,
                rewound: false,
                images: 0,
                image_data: Vec::new(),
            });
        }
        cx.notify();
    });
    assert!(!drawn(cx, "outgoing-message-0"), "the log's message replaced it");
    assert!(drawn(cx, "on-queue-outgoing-0"));
}

type Calls = std::sync::Arc<std::sync::Mutex<Vec<(String, serde_json::Value)>>>;
type Answer = futures::channel::oneshot::Sender<Result<serde_json::Value, String>>;
/// Each command waiting for its answer, with the id of the message it sends.
type Unanswered = std::sync::Arc<std::sync::Mutex<Vec<(String, Answer)>>>;

/// The machine's commands, recorded; each waits for [`take`], as a waking machine's.
fn record_calls(
    workspace: &Entity<Workspace>,
    session: &'static str,
    cx: &mut VisualTestContext,
) -> (Calls, Unanswered) {
    let calls = Calls::default();
    let sent = calls.clone();
    let unanswered = Unanswered::default();
    let waits = unanswered.clone();
    let runs = crate::workspace::runs::Runs::deferred(
        "cm_1",
        std::sync::Arc::new(move |command, args| {
            let message_id = args["messageId"].as_str().unwrap_or_default().to_string();
            // Its answer waits before the call shows, so a send seen by [`wait_sent`] can be taken.
            let (send, receive) = futures::channel::oneshot::channel();
            waits.lock().unwrap().push((message_id, send));
            sent.lock().unwrap().push((command.to_string(), args));
            receive
        }),
    );
    workspace.update(cx, |workspace, _| {
        workspace.code_state.run_fixtures.insert(session.into(), runs);
    });
    listed(workspace, session, cx);
    (calls, unanswered)
}

/// Its machine lists the session, so sends go there (`session_key.rs`). The test's store is empty: a read of it drops
/// the list, so it is listed again where a send follows.
fn listed(workspace: &Entity<Workspace>, session: &'static str, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, _| {
        let session = tests::session(session, "cloud-web", None);
        workspace.projects = vec![tests::project("cloud-web", Some("cm_1"), vec![session])];
    });
}

/// The machine takes what was sent to it: each send is answered, and the window hears it.
fn take(workspace: &Entity<Workspace>, session: &'static str, unanswered: &Unanswered, cx: &mut VisualTestContext) {
    let answers: Vec<(String, Answer)> = unanswered.lock().unwrap().drain(..).collect();
    for (message_id, answer) in answers {
        listed(workspace, session, cx);
        let _ = answer.send(Ok(serde_json::Value::Null));
        let event = crate::code_run::CodeEvent::Sent {
            thread_id: session.into(),
            message_id,
        };
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.on_code_events(vec![event], window, cx)
        });
    }
    cx.run_until_parked();
    listed(workspace, session, cx);
}

fn sent_texts(calls: &Calls) -> Vec<String> {
    calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(command, _)| command == "wb_send")
        .filter_map(|(_, args)| args.get("text").and_then(|text| text.as_str()).map(String::from))
        .collect()
}

/// Until `count` messages left this computer: sends go on the code runtime, not the window's executor.
fn wait_sent(calls: &Calls, count: usize, cx: &mut VisualTestContext) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while sent_texts(calls).len() < count {
        cx.run_until_parked();
        assert!(
            std::time::Instant::now() < deadline,
            "send {count} never went: {:?}",
            calls.lock().unwrap()
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn type_and_send(workspace: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) {
    let text = text.to_string();
    workspace.update_in(cx, move |workspace, window, cx| {
        workspace
            .composer
            .text
            .update(cx, |state, cx| state.set_value(text.clone(), window, cx));
        workspace.submit_code(text, false, window, cx);
    });
    cx.run_until_parked();
}

/// The design's "Edit a message on its way" board: messages sent behind one on its way stay on this computer, where
/// the pencil rewrites them in the composer, in their place. Each goes once nothing is ahead of it, with its new words.
#[gpui_kit::test]
fn messages_behind_one_on_its_way_wait_here_and_can_be_rewritten(cx: &mut TestAppContext) {
    const SESSION: &str = "cs_rewrite";
    let (workspace, cx) = starting_machine_for(cx, SESSION);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let (calls, unanswered) = record_calls(&workspace, SESSION, cx);
    type_and_send(&workspace, "Find why the login test fails", cx);
    type_and_send(&workspace, "Then add a test", cx);
    type_and_send(&workspace, "And update the docs", cx);
    wait_sent(&calls, 1, cx);
    assert_eq!(
        sent_texts(&calls),
        ["Find why the login test fails"],
        "only the first left this computer"
    );
    let ids: Vec<u64> = workspace.read_with(cx, |workspace, _| {
        let held = workspace.cloud_ui.outgoing.held(SESSION).expect("the others wait here");
        held.texts().into_iter().map(|(id, _)| id).collect()
    });
    let held_row: &'static str = Box::leak(format!("on-queue-held-{}", ids[0]).into_boxed_str());
    let held_edit: &'static str = Box::leak(format!("held-edit-{}", ids[0]).into_boxed_str());
    assert!(drawn(cx, "outgoing-message-0"), "the first in the transcript");
    assert!(drawn(cx, held_row), "the others on the composer");
    assert!(drawn(cx, held_edit), "with a pencil");

    // The pencil: the words go into the composer, the row says Editing in its place.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.edit_waiting(crate::workspace::queued_edit::WaitingPlace::Machine, ids[0], window, cx)
    });
    assert!(drawn(cx, "queued-editing-row"));
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.composer.text.read(cx).value().as_ref(), "Then add a test");
    });
    // The machine takes the first meanwhile: the one being rewritten does not go.
    take(&workspace, SESSION, &unanswered, cx);
    assert_eq!(sent_texts(&calls), ["Find why the login test fails"]);

    // Save: it goes with its new words, and the last waits behind it.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.composer.text.update(cx, |state, cx| {
            state.set_value("Then add a test for the expired token", window, cx)
        });
        assert!(workspace.save_queued_edit(window, cx));
    });
    wait_sent(&calls, 2, cx);
    assert_eq!(
        sent_texts(&calls),
        ["Find why the login test fails", "Then add a test for the expired token"]
    );
    take(&workspace, SESSION, &unanswered, cx);
    wait_sent(&calls, 3, cx);
    assert_eq!(
        sent_texts(&calls).last().map(String::as_str),
        Some("And update the docs")
    );
}

/// Leaving the session ends a rewrite of a message held behind one on its way. When the machine took the first
/// meanwhile, no event is coming: the held message goes as it was when the view changes, and the last one after it.
#[gpui_kit::test]
fn leaving_the_session_while_a_held_message_is_rewritten_lets_the_queue_go(cx: &mut TestAppContext) {
    const SESSION: &str = "cs_leave";
    let (workspace, cx) = starting_machine_for(cx, SESSION);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let (calls, unanswered) = record_calls(&workspace, SESSION, cx);
    type_and_send(&workspace, "Find why the login test fails", cx);
    type_and_send(&workspace, "Then add a test", cx);
    type_and_send(&workspace, "And update the docs", cx);
    wait_sent(&calls, 1, cx);
    let id = workspace.read_with(cx, |workspace, _| {
        let held = workspace.cloud_ui.outgoing.held(SESSION).expect("the others wait here");
        held.texts()[0].0
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.edit_waiting(crate::workspace::queued_edit::WaitingPlace::Machine, id, window, cx)
    });
    take(&workspace, SESSION, &unanswered, cx);
    assert_eq!(
        sent_texts(&calls),
        ["Find why the login test fails"],
        "the one being rewritten waits"
    );

    workspace.update(cx, |workspace, cx| workspace.set_view(View::NewCode, cx));
    wait_sent(&calls, 2, cx);
    assert_eq!(
        sent_texts(&calls),
        ["Find why the login test fails", "Then add a test"],
        "the edit ended with the view, and the held message went as it was"
    );
    take(&workspace, SESSION, &unanswered, cx);
    wait_sent(&calls, 3, cx);
    assert_eq!(
        sent_texts(&calls).last().map(String::as_str),
        Some("And update the docs")
    );
}

/// The design's "Not sent" board: a message the machine refuses stays in the transcript with why, instead of jumping
/// back into the composer. Try again sends it again; Edit puts it back in the composer.
#[gpui_kit::test]
fn a_refused_message_stays_in_the_transcript_with_try_again_and_edit(cx: &mut TestAppContext) {
    const SESSION: &str = "cs_refused";
    let (workspace, cx) = starting_machine_for(cx, SESSION);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let (calls, unanswered) = record_calls(&workspace, SESSION, cx);
    type_and_send(&workspace, "Find why the login test fails", cx);
    wait_sent(&calls, 1, cx);
    // The machine refuses each send waiting for its answer, by the id it carries.
    let refuse = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        let answers: Vec<(String, Answer)> = unanswered.lock().unwrap().drain(..).collect();
        assert!(!answers.is_empty(), "a send waits for its answer");
        for (message_id, answer) in answers {
            let _ = answer.send(Err(format!("No session {SESSION}.")));
            listed(workspace, SESSION, cx);
            workspace.update_in(cx, |workspace, window, cx| {
                let event = crate::code_run::CodeEvent::Unsent {
                    thread_id: SESSION.into(),
                    message_id: Some(message_id),
                    text: "Find why the login test fails".into(),
                    attachments: Default::default(),
                    error: format!("No session {SESSION}."),
                };
                workspace.on_code_events(vec![event], window, cx)
            });
        }
        cx.run_until_parked();
        listed(workspace, SESSION, cx);
    };
    refuse(&workspace, cx);
    assert!(drawn(cx, "refused-message-0"), "it stays in the transcript");
    assert!(drawn(cx, "refused-line-0"), "with Not sent and why");
    assert!(!drawn(cx, "outgoing-message-0"), "no longer on its way");
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.composer.text.read(cx).value().as_ref(),
            "",
            "not in the composer"
        );
    });

    workspace.update(cx, |workspace, cx| workspace.retry_refused(0, cx));
    wait_sent(&calls, 2, cx);
    assert!(!drawn(cx, "refused-message-0"));
    assert!(drawn(cx, "outgoing-message-0"), "on its way again");
    let ids: Vec<String> = calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(command, _)| command == "wb_send")
        .filter_map(|(_, args)| args["messageId"].as_str().map(String::from))
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1], "a new send, with a new id");
    assert_eq!(
        sent_texts(&calls),
        ["Find why the login test fails", "Find why the login test fails"]
    );

    refuse(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| workspace.edit_refused(0, window, cx));
    assert!(!drawn(cx, "refused-message-0"));
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.composer.text.read(cx).value().as_ref(),
            "Find why the login test fails"
        );
    });
}

#[gpui_kit::test]
fn a_message_for_a_session_its_machine_lost_comes_back_in_words_above_the_composer(cx: &mut TestAppContext) {
    let (workspace, cx) = starting_machine(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(760.), gpui_kit::px(700.)));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.unsent(
            "cs_1",
            "And the tests".into(),
            Default::default(),
            "No session cs_1.".into(),
            window,
            cx,
        );
        let note = workspace.composer.state(cx).note.clone().expect("the reason");
        assert!(!note.contains("cs_1"), "{note}");
        assert_eq!(workspace.composer.text.read(cx).value().to_string(), "And the tests");
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let line = cx.debug_bounds("composer-note-line").expect("the note");
    let text = cx.debug_bounds("composer-note-text").expect("its words");
    let surface = cx.debug_bounds("composer-surface").expect("the composer's box");
    // The note stays out of the box's ring, and its words wrap within the box's width.
    assert!(
        line.bottom() <= surface.top(),
        "over the box: {line:?} over {surface:?}"
    );
    assert!(
        text.left() >= surface.left() && text.right() <= surface.right(),
        "as wide as the box at most: {text:?} in {surface:?}"
    );
    assert!(text.right() <= line.right(), "{text:?} in {line:?}");
}
