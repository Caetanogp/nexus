//! The voice pane in a window with no display (`voice-pane.test.ts`): fake ears, a fake agent API and a fake voice.

use std::cell::RefCell;

use std::rc::Rc;
use std::time::Duration;

use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use nexus_desktop_core::agent::Message;

use super::{Heard, Hearing, Senses, Speaker, VoiceEvent, VoicePane, VoiceState};
use nexus_desktop_models::agent::{Chunk, Stream};

#[derive(Default)]
struct World {
    ears: Vec<UnboundedSender<Heard>>,
    asks: Vec<(String, UnboundedSender<Chunk>)>,
    said: Vec<String>,
    more: Vec<String>,
    closed: bool,
    stops: usize,
    speaking: bool,
    /// The words the voice has begun, as it reports them.
    words: Option<usize>,
}

#[derive(Clone, Default)]
struct Fake(Rc<RefCell<World>>);

impl Senses for Fake {
    fn hear(&self) -> Hearing {
        let (out, events) = unbounded();
        self.0.borrow_mut().ears.push(out);
        Hearing { events, _stop: None }
    }

    fn ask(&self, call: nexus_desktop_models::agent::Call) -> Stream {
        let nexus_desktop_models::agent::Call::Ask { body } = call else {
            panic!("only asks")
        };
        let (out, chunks) = unbounded();
        self.0.borrow_mut().asks.push((body, out));
        Stream { chunks, _stop: None }
    }
}

impl Speaker for Fake {
    fn speak(&mut self, text: &str) -> bool {
        let mut world = self.0.borrow_mut();
        world.said.push(text.to_string());
        world.speaking = true;
        true
    }

    fn more(&mut self, text: &str) {
        self.0.borrow_mut().more.push(text.to_string());
    }

    fn close(&mut self) {
        self.0.borrow_mut().closed = true;
    }

    fn stop(&mut self) {
        let mut world = self.0.borrow_mut();
        world.stops += 1;
        world.speaking = false;
    }

    fn speaking(&self) -> bool {
        self.0.borrow().speaking
    }

    fn progress(&self) -> super::super::speaker::Progress {
        super::super::speaker::Progress {
            words: self.0.borrow().words,
            ..Default::default()
        }
    }
}

impl Fake {
    fn hear(&self, heard: Heard) {
        let world = self.0.borrow();
        world
            .ears
            .last()
            .expect("open ears")
            .unbounded_send(heard)
            .expect("the pane listens");
    }

    /// The agent API answers the last ask with `messages`, in conversation `c-1`.
    fn answer(&self, messages: serde_json::Value) {
        let done = serde_json::json!({ "status": 200, "conversation": "c-1", "messages": messages });
        let world = self.0.borrow();
        let (_, out) = world.asks.last().expect("an ask");
        for chunk in [
            Chunk::Head {
                status: 200,
                content_type: "text/event-stream".into(),
            },
            Chunk::Data(format!("event: done\ndata: {done}\n\n").into_bytes()),
            Chunk::End,
        ] {
            out.unbounded_send(chunk).expect("the pane reads the answer");
        }
    }

    /// The agent API streams the last ask's answer as these text deltas, not done yet.
    fn stream(&self, deltas: &[&str]) {
        let world = self.0.borrow();
        let (_, out) = world.asks.last().expect("an ask");
        out.unbounded_send(Chunk::Head {
            status: 200,
            content_type: "text/event-stream".into(),
        })
        .expect("the pane reads the answer");
        for delta in deltas {
            let data = serde_json::json!({ "delta": delta });
            out.unbounded_send(Chunk::Data(format!("event: text\ndata: {data}\n\n").into_bytes()))
                .expect("the pane reads the answer");
        }
    }

    /// The streamed answer ends with `messages`.
    fn done(&self, messages: serde_json::Value) {
        let done = serde_json::json!({ "status": 200, "conversation": "c-1", "messages": messages });
        let world = self.0.borrow();
        let (_, out) = world.asks.last().expect("an ask");
        for chunk in [
            Chunk::Data(format!("event: done\ndata: {done}\n\n").into_bytes()),
            Chunk::End,
        ] {
            out.unbounded_send(chunk).expect("the pane reads the answer");
        }
    }

    fn finish_speaking(&self) {
        self.0.borrow_mut().speaking = false;
    }
}

/// A window with an open pane whose ears opened, and every event it sent.
fn pane(
    cx: &mut TestAppContext,
) -> (
    Entity<VoicePane>,
    Fake,
    Rc<RefCell<Vec<VoiceEvent>>>,
    &mut VisualTestContext,
) {
    open(cx, false)
}

/// [`pane`], for the Assistant or, with `session`, for a Code session.
fn open(
    cx: &mut TestAppContext,
    session: bool,
) -> (
    Entity<VoicePane>,
    Fake,
    Rc<RefCell<Vec<VoiceEvent>>>,
    &mut VisualTestContext,
) {
    let fake = Fake::default();
    let (senses, speaker) = (fake.clone(), fake.clone());
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(nexus_desktop_ui::palette::Theme(
            nexus_desktop_ui::palette::Palette::for_choice(
                nexus_desktop_ui::palette::ThemeChoice::Dark,
                gpui_kit::WindowAppearance::Dark,
            ),
        ));
    });
    let (pane, cx) = cx.add_window_view(move |window, cx| match session {
        true => VoicePane::for_place(Rc::new(senses), Box::new(speaker), "session", window, cx),
        false => VoicePane::new(Rc::new(senses), Box::new(speaker), None, window, cx),
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&pane, move |_, event: &VoiceEvent, _| {
            seen.borrow_mut().push(event.clone())
        })
        .detach()
    });
    assert_eq!(fake.0.borrow().ears.len(), 1, "the microphone opens when voice starts");
    fake.hear(Heard::Opened);
    cx.run_until_parked();
    (pane, fake, events, cx)
}

fn state(pane: &Entity<VoicePane>, cx: &mut VisualTestContext) -> VoiceState {
    pane.read_with(cx, |pane, _| pane.state())
}

fn shows(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector).is_some()
}

const WRITE: &str = r#"[{ "kind": "answer", "text": "Here's the text. Send it?", "model": "m" },
    { "kind": "pending_action", "card": "c1", "approveUrl": "https://nexus.example/a", "detail": "",
      "write": { "connector": "gmail", "operation": "send", "summary": "Text Ana, Dev and Sam", "effect": "write" } }]"#;

/// The pane after "Tell Ana, Dev and Sam about Friday." and Nexus's answer, speaking.
fn speaking(
    cx: &mut TestAppContext,
) -> (
    Entity<VoicePane>,
    Fake,
    Rc<RefCell<Vec<VoiceEvent>>>,
    &mut VisualTestContext,
) {
    let (pane, fake, events, cx) = pane(cx);
    fake.hear(Heard::Turn("Tell Ana, Dev and Sam about Friday.".into()));
    cx.run_until_parked();
    assert_eq!(state(&pane, cx), VoiceState::Thinking);
    fake.answer(serde_json::from_str(WRITE).expect("JSON"));
    cx.run_until_parked();
    assert_eq!(state(&pane, cx), VoiceState::Speaking);
    (pane, fake, events, cx)
}

#[gpui_kit::test]
fn it_listens_with_the_pane_focused_and_mute_type_end_in_order(cx: &mut TestAppContext) {
    let (pane, _, _, cx) = pane(cx);
    assert_eq!(state(&pane, cx), VoiceState::Listening);
    let focused = cx.update(|window, cx| pane.read(cx).focus.is_focused(window));
    assert!(focused, "the pane takes the focus, not End");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let mute = cx.debug_bounds("voice-mute").expect("Mute");
    let typing = cx.debug_bounds("voice-type").expect("Type");
    let end = cx.debug_bounds("voice-end").expect("End");
    assert!(mute.left() < typing.left() && typing.left() < end.left());
}

/// Draws the window twice: the caption's fade follows the layout of the frame before.
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

#[gpui_kit::test]
fn mute_type_end_are_round_buttons_in_one_row_with_their_names_under_them(cx: &mut TestAppContext) {
    let (_, _, _, cx) = pane(cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let buttons = ["voice-mute", "voice-type", "voice-end"].map(|id| cx.debug_bounds(id).expect(id));
    let [mute, typing, end] = buttons;
    // One row, in order, the same size, and spaced alike.
    assert!(mute.right() < typing.left() && typing.right() < end.left());
    for button in [typing, end] {
        assert!((button.top() - mute.top()).abs() < gpui_kit::px(0.5), "{button:?}");
        assert_eq!(button.size, mute.size);
    }
    assert!(((typing.left() - mute.right()) - (end.left() - typing.right())).abs() < gpui_kit::px(0.5));
    // Each holds a 52 px disc and its name under it: taller than the disc.
    assert!(mute.size.width >= gpui_kit::px(super::DISC), "{mute:?}");
    assert!(mute.size.height > gpui_kit::px(super::DISC + 8.), "{mute:?}");
    // The row is centred in the pane.
    let pane = cx.debug_bounds("voice-pane").expect("the pane");
    let middle = (mute.left() + end.right()) / 2.;
    assert!(
        (middle - pane.center().x).abs() < gpui_kit::px(1.),
        "{middle:?} in {pane:?}"
    );
    // Each name sits under its disc, centred on it.
    for (id, disc, name) in [
        ("voice-mute", "voice-mute-disc", "voice-mute-name"),
        ("voice-type", "voice-type-disc", "voice-type-name"),
        ("voice-end", "voice-end-disc", "voice-end-name"),
    ] {
        let disc = cx.debug_bounds(disc).expect("a disc");
        let name = cx.debug_bounds(name).expect("a name");
        assert_eq!(disc.size.width, gpui_kit::px(super::DISC));
        assert!(
            name.top() >= disc.bottom() + gpui_kit::px(8.) - gpui_kit::px(0.5),
            "{name:?} under {disc:?}"
        );
        assert!((name.center().x - disc.center().x).abs() < gpui_kit::px(1.), "{id}");
    }
}

#[gpui_kit::test]
fn a_short_answer_has_no_fade_and_a_long_one_fades_its_top(cx: &mut TestAppContext) {
    let (_, fake, _, cx) = pane(cx);
    fake.hear(Heard::Turn("Is it raining?".into()));
    cx.run_until_parked();
    fake.answer(serde_json::json!([{ "kind": "answer", "text": "No.", "model": "m" }]));
    cx.run_until_parked();
    settle(cx);
    assert!(cx.debug_bounds("voice-caption-said").is_some());
    assert!(
        cx.debug_bounds("voice-caption-fade").is_none(),
        "nothing is cut, so nothing fades"
    );
    fake.finish_speaking();
    cx.executor().advance_clock(Duration::from_millis(500));
    fake.hear(Heard::Turn("Tell me about Perelman.".into()));
    cx.run_until_parked();
    fake.answer(serde_json::json!([{ "kind": "answer", "text": long_answer(), "model": "m" }]));
    cx.run_until_parked();
    settle(cx);
    let room = cx.debug_bounds("voice-caption-said-room").expect("the room");
    let fade = cx.debug_bounds("voice-caption-fade").expect("the top fades");
    assert_eq!(fade.top(), room.top());
    assert_eq!(fade.size.width, room.size.width);
    assert!((fade.size.height - gpui_kit::px(super::SAID_LINE)).abs() < gpui_kit::px(0.5));
}

#[test]
fn the_caption_is_cut_only_when_it_starts_above_its_room() {
    use gpui_kit::{Bounds, point, px, size};
    let text = |top: f32| Bounds::new(point(px(0.), px(top)), size(px(300.), px(200.)));
    assert!(super::cut_above(text(40.), px(100.)));
    assert!(!super::cut_above(text(100.), px(100.)));
    assert!(
        !super::cut_above(text(99.8), px(100.)),
        "half a pixel of rounding is not a cut"
    );
}

#[gpui_kit::test]
fn a_spoken_turn_is_asked_in_the_conversation_said_and_captioned_both_sides(cx: &mut TestAppContext) {
    let (pane, fake, events, cx) = speaking(cx);
    let body = fake.0.borrow().asks[0].0.clone();
    assert!(body.contains("Tell Ana, Dev and Sam about Friday."), "{body}");
    assert_eq!(
        fake.0.borrow().said,
        ["Here's the text. Send it? Text Ana, Dev and Sam. That needs your approval in the thread."]
    );
    assert!(shows("voice-caption-you", cx) && shows("voice-caption-nexus", cx));
    assert!(events.borrow().contains(&VoiceEvent::Kept("c-1".into())));
    // The voice ends: it rests on Needs you, the dot under the mark.
    fake.finish_speaking();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(state(&pane, cx), VoiceState::NeedsYou);
    assert!(shows("voice-mark-dot", cx));
    // The next turn continues the conversation.
    fake.hear(Heard::Turn("And book the Uber.".into()));
    cx.run_until_parked();
    let body = fake.0.borrow().asks[1].0.clone();
    assert!(body.contains("\"conversation\":\"c-1\""), "{body}");
}

#[gpui_kit::test]
fn a_code_sessions_turn_is_relayed_not_asked_and_its_answer_said(cx: &mut TestAppContext) {
    let (pane, fake, events, cx) = open(cx, true);
    fake.hear(Heard::Turn("Run the tests.".into()));
    cx.run_until_parked();
    assert_eq!(state(&pane, cx), VoiceState::Thinking);
    assert!(
        fake.0.borrow().asks.is_empty(),
        "a session's turn never goes to the agent API"
    );
    let relayed = events.borrow().iter().find_map(|event| match event {
        VoiceEvent::Relay { turn, words } => Some((*turn, words.clone())),
        _ => None,
    });
    let (turn, words) = relayed.expect("the turn goes to the session");
    assert_eq!(words, "Run the tests.");
    pane.update(cx, |pane, cx| {
        pane.answered(
            turn,
            crate::call::VoiceReply::Said {
                say: "All tests pass.".into(),
                needs_you: false,
                messages: Vec::new(),
            },
            cx,
        )
    });
    cx.run_until_parked();
    assert_eq!(state(&pane, cx), VoiceState::Speaking);
    assert_eq!(fake.0.borrow().said, ["All tests pass."]);
    assert!(shows("voice-caption-you", cx) && shows("voice-caption-nexus", cx));
}

#[gpui_kit::test]
fn space_talks_over_nexus_and_it_rests_after_600_ms(cx: &mut TestAppContext) {
    let (pane, fake, _, cx) = speaking(cx);
    cx.simulate_keystrokes("space");
    assert_eq!(state(&pane, cx), VoiceState::Interrupted);
    assert_eq!(fake.0.borrow().stops, 1);
    cx.executor().advance_clock(Duration::from_millis(YIELD_MS - 1));
    cx.run_until_parked();
    assert_eq!(state(&pane, cx), VoiceState::Interrupted, "it yields 600 ms");
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    // The answer asked for a write: the call rests on Needs you, and the person's next words make it listen.
    assert_eq!(state(&pane, cx), VoiceState::NeedsYou);
    fake.hear(Heard::Words("and book".into()));
    cx.run_until_parked();
    assert_eq!(state(&pane, cx), VoiceState::Listening);
}

#[gpui_kit::test]
fn esc_leaves_voice_and_lands_the_card_and_the_write(cx: &mut TestAppContext) {
    let (pane, fake, events, cx) = speaking(cx);
    cx.simulate_keystrokes("escape");
    assert!(pane.read_with(cx, |pane, _| pane.ended()));
    assert_eq!(fake.0.borrow().stops, 1, "the voice stops at once");
    let events = events.borrow();
    let Some(VoiceEvent::Ended { summary, writes }) = events.last() else {
        panic!("the call ended: {events:?}")
    };
    let summary = summary.as_ref().expect("a card");
    assert!(summary.acted);
    assert_eq!(summary.done, ["Text Ana, Dev and Sam: waits for your approval"]);
    assert!(matches!(writes.as_slice(), [Message::PendingAction { card, .. }] if card == "c1"));
}

#[gpui_kit::test]
fn an_answer_still_coming_lands_once_it_arrives(cx: &mut TestAppContext) {
    let (pane, fake, events, cx) = pane(cx);
    fake.hear(Heard::Turn("What's happening with dinner?".into()));
    cx.run_until_parked();
    pane.update(cx, |pane, cx| pane.end(cx));
    assert!(
        events
            .borrow()
            .iter()
            .all(|event| !matches!(event, VoiceEvent::Ended { .. }))
    );
    fake.answer(serde_json::json!([{ "kind": "answer", "text": "Booked: Nopa, Friday at 7:30.", "model": "m" }]));
    cx.run_until_parked();
    assert!(fake.0.borrow().said.is_empty(), "an answer after the end is not spoken");
    let events = events.borrow();
    let Some(VoiceEvent::Ended { summary, writes }) = events.last() else {
        panic!("the call ended")
    };
    let summary = summary.as_ref().expect("a card");
    assert_eq!(summary.turns.len(), 2);
    assert!(!summary.acted && writes.is_empty());
}

#[gpui_kit::test]
fn a_poor_connection_offers_text_and_typing_asks_a_turn(cx: &mut TestAppContext) {
    let (pane, fake, events, cx) = pane(cx);
    fake.hear(Heard::Lost);
    cx.run_until_parked();
    assert_eq!(state(&pane, cx), VoiceState::PoorConnection);
    assert!(shows("voice-switch-to-text", cx));
    let bounds = cx.debug_bounds("voice-switch-to-text").expect("the offer");
    cx.simulate_click(bounds.center(), gpui_kit::Modifiers::none());
    assert!(events.borrow().contains(&VoiceEvent::SwitchToText));
    assert!(
        pane.read_with(cx, |pane, _| pane.ended()),
        "switching to text ends the call"
    );
}

#[gpui_kit::test]
fn a_typed_turn_is_asked(cx: &mut TestAppContext) {
    let (pane, fake, _, cx) = pane(cx);
    pane.update(cx, |pane, cx| pane.type_words("Book the Uber", cx));
    cx.run_until_parked();
    assert!(fake.0.borrow().asks[0].0.contains("Book the Uber"));
}

#[gpui_kit::test]
fn mute_closes_the_ears_and_says_so(cx: &mut TestAppContext) {
    let (pane, fake, _, cx) = pane(cx);
    pane.update(cx, |pane, cx| pane.toggle_mute(cx));
    cx.run_until_parked();
    assert_eq!(state(&pane, cx), VoiceState::Muted);
    assert!(fake.0.borrow().ears[0].is_closed(), "the microphone closed");
    pane.update(cx, |pane, cx| pane.toggle_mute(cx));
    assert_eq!(fake.0.borrow().ears.len(), 2, "unmuting opens it again");
}

use super::super::call::YIELD_MS;

/// About 250 words, as the explanation that broke the pane.
fn long_answer() -> String {
    let sentence = "Perelman proved the Poincaré conjecture with Richard Hamilton's Ricci flow, cutting the \
        manifold where the flow would pinch, and he turned down both the Fields Medal and the Millennium Prize. ";
    let mut text = sentence.repeat(8);
    text.push_str("The last words are these.");
    text
}

#[gpui_kit::test]
fn a_long_answer_in_a_short_pane_keeps_its_newest_lines_between_the_mark_and_the_foot(cx: &mut TestAppContext) {
    let (pane, fake, _, cx) = pane(cx);
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(400.), gpui_kit::px(560.)));
    let question = "Can you explain to me, slowly and with all the history you know, how the Poincaré conjecture \
        was finally proved, who proved it, what tools they used, and why it took a whole century to get there?";
    fake.hear(Heard::Turn(question.into()));
    cx.run_until_parked();
    let messages = serde_json::json!([{ "kind": "answer", "text": long_answer(), "model": "m" }]);
    fake.answer(messages);
    cx.run_until_parked();
    assert_eq!(state(&pane, cx), VoiceState::Speaking);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let bounds = |selector: &'static str, cx: &mut VisualTestContext| {
        cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} shows"))
    };
    let head = bounds("voice-head", cx);
    let mark = bounds("voice-mark", cx);
    let word = bounds("voice-word", cx);
    let captions = bounds("voice-captions", cx);
    let you = bounds("voice-caption-you", cx);
    let room = bounds("voice-caption-said-room", cx);
    let said = bounds("voice-caption-said", cx);
    let foot = bounds("voice-mute", cx);
    assert!(mark.top() >= head.bottom(), "the mark stays under the header");
    assert!(
        word.top() >= mark.bottom() - gpui_kit::px(1.),
        "the word stays under the mark"
    );
    assert!(
        captions.top() >= word.bottom(),
        "the captions stay under the mark's word"
    );
    assert!(captions.bottom() <= foot.top(), "the captions stay above the foot");
    assert!(you.top() >= captions.top() && room.bottom() <= captions.bottom());
    // The person's line is two lines at most, under its label.
    assert!(you.size.height <= gpui_kit::px(18. + 2. * 19.6 + 1.), "{you:?}");
    // Nexus's caption shows the part said now: its last line sits at the bottom of the room, the older ones are cut.
    assert!(room.size.height <= gpui_kit::px(6. * 23. + 1.), "{room:?}");
    assert!(
        (said.bottom() - room.bottom()).abs() < gpui_kit::px(1.),
        "{said:?} in {room:?}"
    );
    assert!(said.top() < room.top(), "the start of a long answer is clipped");
}

#[gpui_kit::test]
fn a_streamed_answer_is_said_sentence_by_sentence_and_captioned_as_it_is_said(cx: &mut TestAppContext) {
    let (pane, fake, events, cx) = pane(cx);
    fake.hear(Heard::Turn("Book the Uber.".into()));
    cx.run_until_parked();
    let body = fake.0.borrow().asks[0].0.clone();
    assert!(body.contains("\"voice\":true"), "the agent knows it is spoken: {body}");
    fake.stream(&["Sure. The Uber", " is about 64 dollars. Want"]);
    cx.run_until_parked();
    assert_eq!(
        state(&pane, cx),
        VoiceState::Speaking,
        "the first sentence speaks before the answer ends"
    );
    assert_eq!(fake.0.borrow().said, ["Sure."]);
    assert_eq!(fake.0.borrow().more, ["The Uber is about 64 dollars."]);
    assert!(!fake.0.borrow().closed);

    // The caption shows the words the voice began, and no more.
    fake.0.borrow_mut().words = Some(2);
    cx.executor().advance_clock(Duration::from_millis(40));
    cx.run_until_parked();
    let caption = |cx: &mut VisualTestContext| pane.read_with(cx, |pane, _| pane.call.caption().0.to_string());
    assert_eq!(caption(cx), "Sure. The");
    assert!(shows("voice-caption-said", cx));

    fake.done(
        serde_json::json!([{ "kind": "answer", "text": "Sure. The Uber is about 64 dollars. Want it?", "model": "m" }]),
    );
    cx.run_until_parked();
    assert_eq!(fake.0.borrow().more, ["The Uber is about 64 dollars.", "Want it?"]);
    assert!(fake.0.borrow().closed, "the voice ends once it said the rest");
    assert!(events.borrow().contains(&VoiceEvent::Kept("c-1".into())));
    fake.finish_speaking();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(state(&pane, cx), VoiceState::Listening);
    assert_eq!(
        caption(cx),
        "Sure. The Uber is about 64 dollars. Want it?",
        "once said, all of it shows"
    );
}
