//! Voice mode in the panel's chat, in a window with no display: the Gateway chat fixture of `gateway_chat/tests.rs`,
//! fake ears and a fake voice.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use core::prelude::v1::test;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::gateway::Event;
use crate::voice::Hearing;
use crate::voice::ears::Heard;
use crate::voice::pane::Senses;
use crate::voice::speaker::{BUILT, Speaker};
use crate::workspace::gateway_chat::tests::{Probe, fixture};

#[derive(Default)]
struct World {
    ears: Vec<UnboundedSender<Heard>>,
    said: Vec<String>,
}

#[derive(Clone, Default)]
struct Fake(Rc<RefCell<World>>);

impl Senses for Fake {
    fn hear(&self) -> Hearing {
        let (out, events) = unbounded();
        self.0.borrow_mut().ears.push(out);
        Hearing { events, _stop: None }
    }

    fn ask(&self, _: crate::agent::Call) -> crate::agent::Stream {
        panic!("the panel's call relays to its chat, never to the agent API")
    }
}

impl Speaker for Fake {
    fn speak(&mut self, text: &str) -> bool {
        self.0.borrow_mut().said.push(text.to_string());
        // Said at once: the call listens again.
        false
    }

    fn stop(&mut self) {}

    fn speaking(&self) -> bool {
        false
    }
}

impl Fake {
    fn hear(&self, heard: Heard) {
        let ears = self.0.borrow();
        ears.ears
            .last()
            .expect("the ears are open")
            .unbounded_send(heard)
            .expect("the ears listen");
    }
}

/// The panel, signed in, on a new chat, registered as the app's panel.
fn panel<'a>(cx: &'a mut TestAppContext, probe: &Probe) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let (panel, cx) = fixture(cx, probe);
    panel.update(cx, |workspace, _| workspace.panel = true);
    let window = panel.update_in(cx, |_, window, _| window.window_handle());
    let workspace = panel.clone();
    let backend = Arc::new(probe.clone());
    cx.cx
        .update(|cx| crate::windows::retention_fixtures::register(backend, window, workspace, true, cx));
    panel.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    (panel, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn call(panel: &Entity<Workspace>, fake: &Fake, cx: &mut VisualTestContext) {
    let fake = fake.clone();
    panel.update_in(cx, |workspace, window, cx| {
        start_with(workspace, Rc::new(fake.clone()), Box::new(fake), window, cx)
    });
    cx.run_until_parked();
    draw(cx);
}

#[gpui_kit::test]
fn the_panels_composer_has_the_voice_button_and_a_call_takes_the_chats_place(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (panel, cx) = panel(cx, &probe);
    draw(cx);
    assert_eq!(
        cx.debug_bounds("panel-voice").is_some(),
        BUILT,
        "the voice button shows on a build with voice (macOS) only"
    );
    assert!(cx.debug_bounds("voice-pane").is_none());

    let fake = Fake::default();
    call(&panel, &fake, cx);
    let pane = cx.debug_bounds("voice-pane").expect("the call view shows");
    // In place of the chat: the bounds of the panel's body, under its head, measured in the same frame. Off macOS the
    // content drops in as the panel opens (`panel_motion::WINDOW`), so the frame's offset applies to both.
    let body = cx.debug_bounds("panel-body").expect("the panel's body");
    assert_eq!(pane, body);
    let window = cx.update(|window, _| window.viewport_size());
    assert_eq!(pane.size.width, window.width);
    if crate::panel_motion::WINDOW {
        // Where the window moves instead of its content, the body reaches the window's foot.
        assert_eq!(pane.bottom(), window.height);
    }
    assert!(cx.debug_bounds("voice-end").is_some(), "Mute · Type · End");
    assert!(
        cx.debug_bounds("panel-voice").is_none(),
        "the composer is under the call"
    );
}

/// The panel's chat is also a `View::Chat`, as the main chat's composer that `session_voice.rs` serves. The panel's own
/// call owns its voice button: the composer shows it once, never with the session call's button beside it.
#[gpui_kit::test]
fn the_panels_composer_has_one_voice_button(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (_panel, cx) = panel(cx, &probe);
    draw(cx);
    assert_eq!(
        cx.debug_bounds("panel-voice").is_some(),
        BUILT,
        "the panel's voice button"
    );
    assert!(
        cx.debug_bounds("code-voice").is_none(),
        "no second voice button beside the panel's"
    );
}

#[gpui_kit::test]
fn a_spoken_turn_goes_into_the_chat_and_its_answer_is_said(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (panel, cx) = panel(cx, &probe);
    let fake = Fake::default();
    call(&panel, &fake, cx);
    fake.hear(Heard::Opened);
    fake.hear(Heard::Turn("What is the capital of France?".into()));
    cx.run_until_parked();
    let asked = probe.asks().last().expect("the turn went into the chat").clone();
    assert_eq!(asked.prompt, "What is the capital of France?");
    panel.update_in(cx, |workspace, window, cx| workspace.sync_gateway_chat(window, cx));
    probe.reply(
        &asked,
        Event::Answered {
            turn: asked.turn,
            content: "Paris is the capital of France.".into(),
            page: None,
            sources: vec![],
        },
    );
    cx.run_until_parked();
    panel.update_in(cx, |workspace, window, cx| workspace.sync_gateway_chat(window, cx));
    cx.run_until_parked();
    assert_eq!(fake.0.borrow().said, ["Paris is the capital of France."]);

    // End lands the call's card under the answer, and the panel keeps it for its next window.
    panel.update_in(cx, |workspace, window, cx| {
        end(workspace, window, cx);
    });
    cx.run_until_parked();
    panel.read_with(cx, |workspace, cx| {
        let last = workspace.open_chat.entries(cx).last().expect("the answer");
        let card = last.voice.as_ref().expect("the call's card");
        assert_eq!(card.turns.len(), 2);
    });
}

#[gpui_kit::test]
fn esc_ends_the_call_before_it_closes_the_panel(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (panel, cx) = panel(cx, &probe);
    let fake = Fake::default();
    call(&panel, &fake, cx);
    assert!(cx.debug_bounds("voice-pane").is_some());

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    draw(cx);
    assert!(cx.debug_bounds("voice-pane").is_none(), "Esc ended the call");
    assert!(panel.read_with(cx, |workspace, cx| pane(workspace, cx).is_none()));
    let closing = cx.cx.update(|cx| crate::windows::panel_state(cx).is_closing());
    assert!(!closing, "the panel stays open");
    assert_eq!(
        cx.debug_bounds("panel-voice").is_some(),
        BUILT,
        "the chat is back, with its voice button on a build with voice"
    );

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let closed = cx
        .cx
        .update(|cx| crate::windows::panel_state(cx).is_closing() || crate::windows::panel(cx).is_none());
    assert!(closed, "the second Esc closes the panel");
}

#[gpui_kit::test]
fn esc_outside_the_pane_ends_the_call_too(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (panel, cx) = panel(cx, &probe);
    let fake = Fake::default();
    call(&panel, &fake, cx);
    // The focus left the pane (a click on the panel's head).
    panel.update_in(cx, |workspace, window, cx| window.focus(&workspace.focus, cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(panel.read_with(cx, |workspace, cx| pane(workspace, cx).is_none()));
    let closing = cx.cx.update(|cx| crate::windows::panel_state(cx).is_closing());
    assert!(!closing, "the panel stays open");
}

/// A call in the panel with a voice that records what it is told, and its first turn asked in the chat.
fn streamed_call(
    panel: &Entity<Workspace>,
    probe: &Probe,
    cx: &mut VisualTestContext,
) -> (
    crate::voice::fakes::Recorder,
    crate::workspace::gateway_chat::tests::Ask,
) {
    let ears = Fake::default();
    let voice = crate::voice::fakes::Recorder::default();
    let speaker = voice.clone();
    panel.update_in(cx, |workspace, window, cx| {
        start_with(workspace, Rc::new(ears.clone()), Box::new(speaker), window, cx)
    });
    cx.run_until_parked();
    ears.hear(Heard::Opened);
    ears.hear(Heard::Turn("What is the capital of France?".into()));
    cx.run_until_parked();
    let asked = probe.asks().last().expect("the turn went into the chat").clone();
    panel.update_in(cx, |workspace, window, cx| workspace.sync_gateway_chat(window, cx));
    (voice, asked)
}

fn reply(
    panel: &Entity<Workspace>,
    probe: &Probe,
    asked: &crate::workspace::gateway_chat::tests::Ask,
    event: Event,
    cx: &mut VisualTestContext,
) {
    probe.reply(asked, event);
    cx.run_until_parked();
    panel.update_in(cx, |workspace, window, cx| workspace.sync_gateway_chat(window, cx));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_panels_answer_is_said_as_it_streams(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (panel, cx) = panel(cx, &probe);
    let (voice, asked) = streamed_call(&panel, &probe, cx);
    let delta = |text: &str| Event::Delta {
        turn: asked.turn,
        text: text.into(),
    };
    reply(&panel, &probe, &asked, delta("Paris is the capital. It has"), cx);
    assert_eq!(
        voice.lines(),
        ["speak: Paris is the capital."],
        "before the answer ends"
    );
    let answered = Event::Answered {
        turn: asked.turn,
        content: "Paris is the capital. It has the Louvre.".into(),
        page: None,
        sources: vec![],
    };
    reply(&panel, &probe, &asked, answered, cx);
    assert_eq!(&voice.lines()[1..], ["more: It has the Louvre.", "close"]);
}

#[gpui_kit::test]
fn the_panels_long_answer_names_the_rest_and_an_empty_one_has_nothing_to_say(cx: &mut TestAppContext) {
    let long = "First point is short. ".repeat(30);
    for (content, last) in [
        (long.as_str(), "The rest is in the chat."),
        ("", crate::voice::relay::CHAT_EMPTY),
    ] {
        let _agents = crate::code_run::fixture_agents(vec![]);
        let probe = Probe::new();
        let (panel, cx) = panel(cx, &probe);
        let (voice, asked) = streamed_call(&panel, &probe, cx);
        let answered = Event::Answered {
            turn: asked.turn,
            content: content.into(),
            page: None,
            sources: vec![],
        };
        reply(&panel, &probe, &asked, answered, cx);
        assert_eq!(voice.words().last().map(String::as_str), Some(last));
    }
}
