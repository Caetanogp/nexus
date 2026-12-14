//! A Code session's and the main chat's calls say the answer as it streams: the first sentence before the turn ends,
//! within the brief's budget, never a tool's output or code, a card announced and never answered. Fake voice, no
//! audio.

use std::sync::Arc;
use std::time::Duration;

use core::prelude::v1::test;
use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};
use nexus_workbench::event::TurnStatus;

use super::*;
use crate::code::Block;
use crate::voice::call::VoiceState;
use crate::voice::fakes::{Recorder, approval, relayed_pane, tool, turn, user};
use crate::workspace::Workspace;
use crate::workspace::machine_source::MachineSource;

const ID: &str = "s1";

fn workspace(view: View, cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::pages::Theme(crate::palette::Palette::for_choice(
            crate::palette::ThemeChoice::Dark,
            gpui_kit::WindowAppearance::Dark,
        )));
    });
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    cx.add_window_view(move |window, cx| {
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
        workspace.view = view;
        workspace
    })
}

/// A call in `place` that asked "Fix the test." as turn 1, and follows it as `relay` or `chat` says.
fn call_in(workspace: &Entity<Workspace>, place: Place, cx: &mut VisualTestContext) -> (Entity<VoicePane>, Recorder) {
    workspace.update_in(cx, |workspace, window, cx| {
        let spoken = if place == Place::Chat { CHAT } else { SESSION };
        let (pane, voice) = relayed_pane(spoken, "Fix the test.", window, cx);
        let chat = (place == Place::Chat).then(|| ChatRelay::new(1, 0));
        let relay = (place != Place::Chat).then(|| Relay::new(1, 10));
        workspace.code_state.voice.call = Some(SessionCall {
            place,
            pane: pane.clone(),
            relay,
            chat,
            launching: None,
            _subscription: cx.observe(&pane, |_, _, _| {}),
        });
        (pane, voice)
    })
}

fn follow(workspace: &Entity<Workspace>, blocks: &[Block], streaming: Option<&str>, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        workspace.code_state.voice.follow(ID, blocks, streaming, cx)
    });
}

/// The voice ends what it was given: the pane hears it stopped.
fn voice_ends(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
}

fn state(pane: &Entity<VoicePane>, cx: &mut VisualTestContext) -> VoiceState {
    pane.read_with(cx, |pane, _| pane.state())
}

#[gpui_kit::test]
fn a_sessions_answer_is_said_as_the_agent_writes_it_never_its_tools_or_code(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(View::NewCode, cx);
    let (pane, voice) = call_in(&workspace, Place::Session(ID.into()), cx);
    let mut blocks = vec![user(11, "Fix the test.")];
    follow(&workspace, &blocks, Some("I found the bug. It is"), cx);
    assert_eq!(voice.lines(), ["speak: I found the bug."], "before the turn ends");
    // The message lands and a tool runs: what is left is said, and the call thinks while the agent works.
    blocks.push(Block::Text("I found the bug. It is in the parser.".into()));
    blocks.push(tool("Bash"));
    follow(&workspace, &blocks, None, cx);
    assert_eq!(&voice.lines()[1..], ["more: It is in the parser.", "close"]);
    voice_ends(cx);
    assert_eq!(state(&pane, cx), VoiceState::Thinking);
    blocks.push(Block::Text("Fixed it:\n\n```rust\nlet x = 1;\n```".into()));
    blocks.push(turn(15, TurnStatus::Completed));
    follow(&workspace, &blocks, None, cx);
    assert_eq!(
        &voice.lines()[3..],
        ["speak: Fixed it:", "more: The code is in the session.", "close"]
    );
    let words = voice.words().join(" ");
    assert!(!words.contains("FAILED") && !words.contains("let x"), "{words}");
    workspace.read_with(cx, |workspace, _| {
        assert!(
            workspace.code_state.voice.call.as_ref().unwrap().relay.is_none(),
            "answered"
        );
    });
}

#[gpui_kit::test]
fn a_long_session_turn_is_said_within_the_budget_and_the_rest_named_once(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(View::NewCode, cx);
    let (_pane, voice) = call_in(&workspace, Place::Session(ID.into()), cx);
    let long = "First point is short. ".repeat(30);
    let mut blocks = vec![user(11, "Fix the test."), Block::Text(long), tool("Edit")];
    follow(&workspace, &blocks, None, cx);
    let said: usize = voice.words().iter().map(|words| words.chars().count() + 1).sum();
    assert!(said <= crate::voice::stream::BRIEF_CHARS + 1, "{said}");
    voice_ends(cx);
    blocks.push(Block::Text("More narration.".into()));
    blocks.push(turn(20, TurnStatus::Completed));
    follow(&workspace, &blocks, None, cx);
    let lines = voice.lines();
    assert_eq!(
        &lines[lines.len() - 2..],
        ["speak: The rest is in the session.", "close"]
    );
    assert_eq!(
        voice.words().iter().filter(|words| words.contains("The rest")).count(),
        1
    );
}

#[gpui_kit::test]
fn a_sessions_approval_is_announced_and_never_answered(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(View::NewCode, cx);
    let (pane, voice) = call_in(&workspace, Place::Session(ID.into()), cx);
    let blocks = vec![user(11, "Clean up."), approval("r1", "rm -rf build", None)];
    follow(&workspace, &blocks, None, cx);
    follow(&workspace, &blocks, None, cx);
    assert_eq!(
        voice.lines(),
        ["speak: The agent needs you in the session: rm -rf build.", "close"],
        "said once"
    );
    voice_ends(cx);
    assert_eq!(
        state(&pane, cx),
        VoiceState::Ready,
        "it rests: the card is the person's"
    );
    workspace.read_with(cx, |workspace, _| {
        assert!(
            workspace.code_state.voice.call.as_ref().unwrap().relay.is_some(),
            "the turn goes on"
        );
    });
}

#[gpui_kit::test]
fn a_session_turn_that_ends_with_nothing_said_says_how_it_ended(cx: &mut TestAppContext) {
    for (status, line) in [
        (TurnStatus::Completed, "Done. The details are in the session."),
        (TurnStatus::Interrupted, "The agent stopped before it finished."),
    ] {
        let (workspace, cx) = workspace(View::NewCode, cx);
        let (_pane, voice) = call_in(&workspace, Place::Session(ID.into()), cx);
        let blocks = vec![user(11, "Go."), tool("Bash"), turn(12, status)];
        follow(&workspace, &blocks, None, cx);
        assert_eq!(voice.lines(), [format!("speak: {line}"), "close".into()]);
    }
}

#[gpui_kit::test]
fn talking_over_a_session_answer_drops_what_was_queued(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(View::NewCode, cx);
    let (pane, voice) = call_in(&workspace, Place::Session(ID.into()), cx);
    let blocks = vec![user(11, "Fix the test.")];
    follow(&workspace, &blocks, Some("First. Second."), cx);
    pane.update(cx, |pane, cx| pane.interrupt(cx));
    assert_eq!(voice.lines().last().map(String::as_str), Some("stop"));
    follow(&workspace, &blocks, Some("First. Second. Third. Fourth."), cx);
    assert!(
        !voice.words().iter().any(|words| words.contains("Third")),
        "the talked-over turn says no more"
    );
}

/// The main chat: the answer's first sentence is said while it streams, and the end with nothing said says so.
#[gpui_kit::test]
fn the_main_chats_answer_is_said_as_it_streams(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(View::Chat, cx);
    let (_pane, voice) = call_in(&workspace, Place::Chat, cx);
    let asked = Line {
        user: true,
        text: "What is Nexus?",
        streaming: false,
        stopped: false,
        error: None,
    };
    let answer = |text, streaming| Line {
        user: false,
        text,
        streaming,
        stopped: false,
        error: None,
    };
    workspace.update(cx, |workspace, cx| {
        let voice = &mut workspace.code_state.voice;
        voice.follow_chat(&[asked.clone(), answer("Nexus is a workbench. It", true)], cx);
    });
    assert_eq!(voice.lines(), ["speak: Nexus is a workbench."], "before it ends");
    workspace.update(cx, |workspace, cx| {
        let voice = &mut workspace.code_state.voice;
        voice.follow_chat(
            &[asked.clone(), answer("Nexus is a workbench. It runs agents.", false)],
            cx,
        );
        assert!(voice.call.as_ref().unwrap().chat.is_none(), "answered");
    });
    assert_eq!(&voice.lines()[1..], ["more: It runs agents.", "close"]);
}

#[gpui_kit::test]
fn the_main_chats_long_answer_names_the_rest_and_an_empty_one_says_done(cx: &mut TestAppContext) {
    let long = "First point is short. ".repeat(30);
    for (text, last) in [
        (long.as_str(), "The rest is in the chat."),
        ("", "Done. The details are in the chat."),
    ] {
        let (workspace, cx) = workspace(View::Chat, cx);
        let (_pane, voice) = call_in(&workspace, Place::Chat, cx);
        let lines = [
            Line {
                user: true,
                text: "Go.",
                streaming: false,
                stopped: false,
                error: None,
            },
            Line {
                user: false,
                text,
                streaming: false,
                stopped: false,
                error: None,
            },
        ];
        workspace.update(cx, |workspace, cx| workspace.code_state.voice.follow_chat(&lines, cx));
        assert_eq!(voice.words().last().map(String::as_str), Some(last));
    }
}
