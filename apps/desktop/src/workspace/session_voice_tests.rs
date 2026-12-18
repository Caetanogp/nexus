//! A session's voice call leaves its end-of-call card in the session's log (`wb_voice_call`): the transcript builds
//! it from the typed event, and the session's view draws it with the Assistant's card. Headless: the fixture of
//! `session_message_tests.rs`.

use super::*;
use crate::code::{Block, Transcript};
use crate::voice::VoiceSummary;
use crate::voice::call::{VoiceTurn, Who};
use crate::workspace::machine_source::MachineSource;
use core::prelude::v1::test;
use nexus_workbench::event::{VoiceCall, WbEvent};
use std::sync::Arc;

const SESSION: &str = "voice-card";

fn summary() -> VoiceSummary {
    VoiceSummary {
        length: "40 s".into(),
        done: vec!["Asked: Run the tests.".into()],
        acted: false,
        line: "40 s · 1 question".into(),
        turns: vec![
            VoiceTurn {
                who: Who::You,
                text: "Run the tests.".into(),
                at: 1_000,
            },
            VoiceTurn {
                who: Who::Nexus,
                text: "All tests pass.".into(),
                at: 9_000,
            },
        ],
        started_at: 1_000,
    }
}

/// The session's log: the person's message, then the call's card.
fn transcript() -> Transcript {
    let call: VoiceCall = summary().into();
    Transcript::of(vec![
        (
            1,
            1,
            WbEvent::User {
                text: "Run the tests.".into(),
                images: Vec::new(),
                from: None,
                inbox_ids: vec![],
            },
        ),
        (2, 2, WbEvent::VoiceCall(call)),
    ])
}

#[test]
fn the_card_is_built_from_the_typed_event_as_it_was_sent() {
    let read = transcript();
    let voice: Vec<&VoiceSummary> = read
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Voice(summary) => Some(summary.as_ref()),
            _ => None,
        })
        .collect();
    assert_eq!(voice, [&summary()]);
}

#[gpui_kit::test]
fn a_session_draws_its_voice_calls_card(cx: &mut TestAppContext) {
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
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace._code_poll = Task::ready(());
        workspace.runner = None;
        workspace.code = None;
        let mut view = crate::workspace::code_view::new_code_view(SESSION.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(SESSION);
        workspace
    });
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        let mut session = crate::workspace::session_keys::tests::session(SESSION);
        session.project_id = "proj".into();
        workspace.projects = vec![crate::code::CodeProject {
            id: "proj".into(),
            name: "proj".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![session],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
        if let View::Code(view) = &mut workspace.view {
            view.set(transcript(), cx);
        }
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        cx.debug_bounds("voice-summary").is_some(),
        "the card shows in the transcript"
    );
}

/// Where the voice button shows: every Code composer that can send, and nowhere else.
#[test]
fn the_voice_button_shows_wherever_the_composer_can_send() {
    let idle = Composer::Session {
        starting: false,
        runs: true,
    };
    assert!(offered(true, true, true, Composer::New), "New session");
    assert!(offered(true, true, true, idle), "a session at rest, at work, or asleep");
    assert!(
        !offered(
            true,
            true,
            true,
            Composer::Session {
                starting: true,
                runs: true
            }
        ),
        "a session still being made"
    );
    assert!(
        !offered(
            true,
            true,
            true,
            Composer::Session {
                starting: false,
                runs: false
            }
        ),
        "a session this window has no commands for"
    );
    for composer in [Composer::New, idle] {
        assert!(
            !offered(true, true, false, composer),
            "read-only: the Nexus app runs them"
        );
        assert!(!offered(true, false, true, composer), "signed out");
        assert!(!offered(false, true, true, composer), "a build without voice");
    }
    assert!(
        !offered(true, true, true, Composer::None),
        "no composer that takes a call"
    );
    assert!(
        offered(true, true, false, Composer::Chat),
        "the main chat needs no Code runner"
    );
    assert!(!offered(true, false, true, Composer::Chat), "signed out");
    assert!(!offered(false, true, true, Composer::Chat), "a build without voice");
    assert!(
        !offered(true, true, true, Composer::Panel),
        "the panel's own call holds its button"
    );
}

#[test]
fn only_a_new_sessions_launching_call_moves_into_the_session() {
    assert!(moves_on_start(&Place::New, Some(1)));
    assert!(!moves_on_start(&Place::New, None), "no spoken turn started it");
    assert!(!moves_on_start(&Place::Session("s".into()), Some(1)));
}

#[test]
fn a_spoken_turn_is_followed_unless_the_composer_refused_it() {
    let session = Place::Session("s".into());
    assert_eq!(sent(&session, 7, false, false, None), Sent::Follow(7), "sent");
    assert_eq!(
        sent(&session, 7, false, true, None),
        Sent::Follow(7),
        "held for a limit: it goes once lifted"
    );
    assert_eq!(
        sent(&session, 7, false, true, Some("Sign out to continue on this provider")),
        Sent::Refused("Sign out to continue on this provider".into())
    );
    assert_eq!(sent(&Place::New, i64::MIN, true, false, None), Sent::Moved);
    assert_eq!(
        sent(&Place::New, i64::MIN, false, true, None),
        Sent::Starting,
        "a check runs first"
    );
    assert_eq!(
        sent(&Place::New, i64::MIN, false, true, Some("Choose a project.")),
        Sent::Refused("Choose a project.".into())
    );
    assert_eq!(
        sent(&Place::Chat, 3, false, false, None),
        Sent::Follow(3),
        "the chat counts its messages"
    );
    assert_eq!(
        sent(
            &Place::Chat,
            3,
            false,
            true,
            Some("Wait for the current account to finish loading before sending.")
        ),
        Sent::Refused("Wait for the current account to finish loading before sending.".into())
    );
}

/// Fake ears and voice: the tests type the turns (`VoicePane::type_words`).
struct Quiet;

impl crate::voice::pane::Senses for Quiet {
    fn hear(&self) -> crate::voice::Hearing {
        let (out, events) = futures::channel::mpsc::unbounded();
        std::mem::forget(out);
        crate::voice::Hearing { events, _stop: None }
    }

    fn ask(&self, _: crate::agent::Call) -> crate::agent::Stream {
        panic!("a Code session's call asks no agent API")
    }
}

impl crate::voice::speaker::Speaker for Quiet {
    fn speak(&mut self, _: &str) -> bool {
        true
    }
    fn stop(&mut self) {}
    fn speaking(&self) -> bool {
        false
    }
}

type Calls = std::sync::Arc<std::sync::Mutex<Vec<(&'static str, serde_json::Value)>>>;

fn recording(calls: &Calls) -> crate::workspace::runs::Runs {
    let sent = calls.clone();
    crate::workspace::runs::Runs::deferred(
        "test-machine",
        Arc::new(move |command, args| {
            sent.lock().unwrap().push((command, args));
            let (send, receive) = futures::channel::oneshot::channel();
            let _ = send.send(Ok(serde_json::Value::Null));
            receive
        }),
    )
}

fn open_call(workspace: &Entity<Workspace>, cx: &mut gpui_kit::VisualTestContext) -> Entity<VoicePane> {
    workspace.update_in(cx, |workspace, window, cx| {
        start_with(workspace, Rc::new(Quiet), Box::new(Quiet), window, cx);
        workspace.code_state.voice.call.as_ref().expect("a call").pane.clone()
    })
}

/// A session at rest (opened from the sidebar, not running): the composer shows the button, and a spoken turn goes
/// to the session as Enter sends a typed message, which resumes it. The relay then waits for that turn's end.
#[gpui_kit::test]
fn a_spoken_turn_reaches_a_session_at_rest_as_typed(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let calls: Calls = Arc::default();
    let runs = recording(&calls);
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
        workspace._code_poll = Task::ready(());
        workspace.auth = crate::workspace::Auth::SignedIn;
        let mut session = crate::workspace::session_keys::tests::session(SESSION);
        session.status = crate::code::Status::Idle;
        workspace.projects = vec![crate::code::CodeProject {
            id: "proj".into(),
            name: "proj".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![session],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
        workspace.code_state.run_fixtures.insert(SESSION.into(), runs);
        let mut view = crate::workspace::code_view::new_code_view(SESSION.into(), window, cx);
        view.loaded = true;
        view.last_seq = 4;
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.code_running(), "the session rests");
        assert_eq!(place_of(&workspace.view), Some(Place::Session(SESSION.into())));
    });
    let pane = open_call(&workspace, cx);
    pane.update(cx, |pane, cx| pane.type_words("Run the tests again", cx));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut sent = loop {
        cx.run_until_parked();
        if let Some((_, args)) = calls.lock().unwrap().iter().find(|(name, _)| *name == "wb_send") {
            break args.clone();
        }
        assert!(
            std::time::Instant::now() < deadline,
            "nothing sent: {:?}",
            calls.lock().unwrap()
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    // Like a typed send, it carries an id of its own, so a send made again reaches the agent once.
    let id = sent.as_object_mut().and_then(|sent| sent.remove("messageId"));
    assert!(
        id.as_ref()
            .and_then(|id| id.as_str())
            .is_some_and(|id| id.starts_with("m_")),
        "the send has an id: {id:?}"
    );
    assert_eq!(
        sent,
        serde_json::json!({ "threadId": SESSION, "text": "Run the tests again", "images": [], "files": [], "queued": true }),
        "the same message Enter sends"
    );
    workspace.read_with(cx, |workspace, cx| {
        let call = workspace.code_state.voice.call.as_ref().expect("the call goes on");
        assert_eq!(
            call.relay,
            Some(Relay::new(1, 4)),
            "it waits for the turn after event 4"
        );
        assert_eq!(workspace.composer.text.read(cx).value().as_ref(), "", "sent as typed");
    });
}

/// New session: the first spoken turn starts the session as Send would, with the composer's choices, and the call goes
/// on in it, following its id once it is made.
#[gpui_kit::test]
fn a_new_sessions_call_moves_into_the_session_its_first_turn_starts(cx: &mut TestAppContext) {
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
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace.view = View::NewCode;
        workspace
    });
    cx.run_until_parked();
    let pane = open_call(&workspace, cx);
    let draft = workspace.update_in(cx, |workspace, window, cx| {
        assert_eq!(workspace.code_state.voice.pane(&Place::New, cx), Some(pane.clone()));
        // The spoken turn is on its way: the composer's send starts the session through the chat view.
        workspace.code_state.voice.call.as_mut().unwrap().launching = Some(1);
        let aside = workspace.code_state.voice.set_aside();
        workspace.reset_chat(cx);
        let new = crate::code_run::NewSession {
            project_id: "proj".into(),
            agent: nexus_workbench::event::SessionAgent::Claude,
            model: None,
            permission_mode: "default".into(),
            effort: None,
            via: nexus_workbench::event::Via::Nexus,
            provider: None,
            worktree: false,
            review: None,
            base: None,
            text: "Fix the flaky test".into(),
            attachments: Default::default(),
        };
        let view = crate::workspace::code_view::pending_code_view(new, window, cx);
        let draft = view.id.clone();
        workspace.set_view(View::Code(view), cx);
        workspace.code_state.voice.bring_back(aside, &draft, cx);
        draft
    });
    workspace.update(cx, |workspace, cx| {
        let call = workspace.code_state.voice.call.as_ref().expect("the call goes on");
        assert_eq!(call.place, Place::Session(draft.clone()));
        assert_eq!(call.relay, Some(Relay::new(1, i64::MIN)));
        assert!(!pane.read(cx).ended());
        // Made: the call follows the session's id.
        assert!(workspace.pending_created(&draft, "made", cx));
        assert_eq!(
            workspace.code_state.voice.call.as_ref().unwrap().place,
            Place::Session("made".into())
        );
        // Another view ends it.
        workspace.set_view(View::Chat, cx);
        assert!(workspace.code_state.voice.call.is_none());
    });
}

/// New session, end to end: the first spoken turn goes through Send, which starts the session with the composer's
/// project and agent and the words as its first prompt, and the call goes on in that session, waiting for its turn.
#[gpui_kit::test]
fn the_first_spoken_turn_in_new_session_is_the_sessions_first_prompt(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let calls: Calls = Arc::default();
    let runs = recording(&calls);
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
        workspace._code_poll = Task::ready(());
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace.code_state.run_fixtures.insert("proj".into(), runs);
        workspace.view = View::NewCode;
        workspace.cloud_ui.on = false;
        workspace.code_form.project = Some("proj".into());
        workspace.code_form.agent = nexus_workbench::event::SessionAgent::Claude;
        workspace
    });
    cx.run_until_parked();
    assert!(
        !workspace.update(cx, |workspace, cx| workspace.start_blocked(cx)),
        "New session can send"
    );
    let pane = open_call(&workspace, cx);
    pane.update(cx, |pane, cx| pane.type_words("Fix the flaky test", cx));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        let View::Code(view) = &workspace.view else {
            panic!("the session's view opens, with {:?}", workspace.composer.state(cx).note)
        };
        let pending = view.pending.as_ref().expect("the session is being made");
        assert_eq!(pending.new.text, "Fix the flaky test");
        assert_eq!(pending.new.project_id, "proj");
        assert_eq!(pending.new.agent, nexus_workbench::event::SessionAgent::Claude);
        let call = workspace.code_state.voice.call.as_ref().expect("the call goes on");
        assert_eq!(call.place, Place::Session(view.id.clone()));
        assert_eq!(call.relay, Some(Relay::new(1, i64::MIN)));
        assert!(!pane.read(cx).ended());
    });
}

fn chat_workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut gpui_kit::VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace.view = View::Chat;
        workspace
    })
}

/// The main chat: the call is the chat's, its spoken turn hears the answer once it ends, and opening another chat ends
/// the call. A chat has no typed events, so no card is sent anywhere.
#[gpui_kit::test]
fn a_chats_call_says_the_answer_and_ends_with_the_chat(cx: &mut TestAppContext) {
    let (workspace, cx) = chat_workspace(cx);
    cx.run_until_parked();
    let pane = open_call(&workspace, cx);
    workspace.update(cx, |workspace, cx| {
        assert_eq!(place_of(&workspace.view), Some(Place::Chat));
        assert_eq!(workspace.code_state.voice.pane(&Place::Chat, cx), Some(pane.clone()));
        workspace.code_state.voice.call.as_mut().unwrap().chat = Some(ChatRelay::new(1, 0));
        let asked = Line {
            user: true,
            text: "What is Nexus?",
            streaming: false,
            stopped: false,
            error: None,
        };
        let mut answer = Line {
            user: false,
            text: "Nexus is",
            streaming: true,
            stopped: false,
            error: None,
        };
        workspace
            .code_state
            .voice
            .follow_chat(&[asked.clone(), answer.clone()], cx);
        assert!(
            workspace.code_state.voice.call.as_ref().unwrap().chat.is_some(),
            "it still streams"
        );
        answer.streaming = false;
        answer.text = "Nexus is a workbench for agents.";
        workspace.code_state.voice.follow_chat(&[asked, answer], cx);
        assert!(
            workspace.code_state.voice.call.as_ref().unwrap().chat.is_none(),
            "answered"
        );
        // Another chat opens in the chat view: the call ends with this one.
        workspace.clear_chat(cx);
        assert!(workspace.code_state.voice.pane(&Place::Chat, cx).is_none());
        assert!(pane.read(cx).ended());
    });
}

/// The chat's composer shows the button signed in, and the chat's view draws the pane beside it while a call is open.
#[gpui_kit::test]
fn the_chat_composer_offers_voice_and_draws_the_pane(cx: &mut TestAppContext) {
    let (workspace, cx) = chat_workspace(cx);
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            available(workspace),
            crate::voice::speaker::BUILT && workspace.session_account_gateway().is_some()
        );
    });
    open_call(&workspace, cx);
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        assert!(open_pane(workspace, cx).is_some(), "the pane is the chat's");
    });
}
