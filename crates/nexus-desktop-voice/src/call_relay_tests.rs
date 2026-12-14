//! A relayed call on a fake clock: its turns go to a place's own agent, whose answer streams back in pieces. The
//! commands stand in for the voice.

use super::*;

const T0: i64 = 1_000;

struct Harness {
    call: Call,
    log: Vec<Command>,
}

impl Harness {
    /// A relayed call that listens, and has asked "Fix the test." as turn 1.
    fn asked() -> Harness {
        let mut h = Harness {
            call: Call::relayed(T0),
            log: Vec::new(),
        };
        h.call.start();
        h.run();
        h.call.ears_opened(1, T0);
        h.call.heard_turn("Fix the test.", T0);
        h.run();
        assert_eq!(h.call.state(), VoiceState::Thinking);
        h
    }

    fn run(&mut self) -> Vec<Command> {
        let commands = self.call.take_commands();
        self.log.extend(commands.iter().cloned());
        commands
    }

    fn sentence(&mut self, text: &str) -> Vec<Command> {
        self.call.streamed(1, text);
        self.run()
    }

    fn said(text: &str) -> VoiceReply {
        VoiceReply::Said {
            say: text.into(),
            needs_you: false,
            messages: Vec::new(),
        }
    }
}

fn speak(text: &str) -> Command {
    Command::Speak {
        turn: 1,
        text: text.into(),
    }
}

fn more(text: &str) -> Command {
    Command::More {
        turn: 1,
        text: text.into(),
    }
}

const FINISH: Command = Command::Finish { turn: 1 };

#[test]
fn the_first_sentence_starts_the_voice_before_the_turn_ends() {
    let mut h = Harness::asked();
    assert_eq!(h.sentence("I found it."), [speak("I found it.")]);
    assert_eq!(h.call.state(), VoiceState::Speaking);
    assert_eq!(h.sentence("It's the parser."), [more("It's the parser.")]);
    assert!(h.call.waits_for(1), "the turn goes on");
}

#[test]
fn a_pause_ends_the_utterance_and_the_call_thinks_until_the_next_prose() {
    let mut h = Harness::asked();
    h.sentence("Running the tests.");
    h.call.paused(1);
    assert_eq!(h.run(), [FINISH]);
    h.call.spoken(1, T0 + 2_000);
    assert_eq!(
        h.call.state(),
        VoiceState::Thinking,
        "the agent works: the ring breathes"
    );
    // The next prose starts the voice again; the caption goes on after what was said.
    assert_eq!(h.sentence("Two failed."), [speak("Two failed.")]);
    assert_eq!(h.call.said, "Running the tests. Two failed.");
    h.call.progress(1, 1);
    assert_eq!(h.call.caption().0, "Running the tests. Two");
}

#[test]
fn prose_that_comes_while_the_voice_ends_its_utterance_follows_it() {
    let mut h = Harness::asked();
    h.sentence("Looking.");
    h.call.paused(1);
    h.run();
    assert!(h.sentence("Found it.").is_empty(), "queued while the voice ends");
    h.call.spoken(1, T0);
    assert_eq!(h.run(), [speak("Found it.")], "said next, and open for more");
    assert_eq!(h.sentence("Fixing."), [more("Fixing.")]);
}

#[test]
fn the_end_adds_its_line_to_what_is_said_once() {
    let mut h = Harness::asked();
    h.sentence("First point.");
    h.call.relay_ended(1, Harness::said("The rest is in the session."), T0);
    assert_eq!(h.run(), [more("The rest is in the session."), FINISH]);
    assert!(!h.call.waits_for(1));
    h.call.spoken(1, T0);
    assert_eq!(h.call.state(), VoiceState::Listening);
    h.call.end(T0);
    let record = h.call.record().expect("nothing is still coming");
    assert_eq!(
        record.turns.last().map(|turn| turn.text.as_str()),
        Some("First point. The rest is in the session.")
    );
}

#[test]
fn an_end_after_a_pause_is_said_once_the_voice_ends() {
    let mut h = Harness::asked();
    h.sentence("Working on it.");
    h.call.paused(1);
    h.run();
    h.call.relay_ended(1, Harness::said("The rest is in the session."), T0);
    assert!(h.run().is_empty(), "the voice still ends its utterance");
    h.call.spoken(1, T0);
    assert_eq!(h.run(), [speak("The rest is in the session."), FINISH]);
}

#[test]
fn a_turn_that_ends_with_nothing_said_says_its_line() {
    let mut h = Harness::asked();
    h.call.paused(1);
    assert!(h.run().is_empty(), "nothing to end");
    assert_eq!(h.call.state(), VoiceState::Thinking);
    h.call
        .relay_ended(1, Harness::said("Done. The details are in the session."), T0);
    assert_eq!(h.run(), [speak("Done. The details are in the session."), FINISH]);
}

#[test]
fn a_card_is_said_and_never_answered() {
    let mut h = Harness::asked();
    h.call.waits(1, "The agent needs you in the session: rm -rf build.");
    assert_eq!(
        h.run(),
        [speak("The agent needs you in the session: rm -rf build."), FINISH]
    );
    h.call.spoken(1, T0);
    assert_eq!(h.call.state(), VoiceState::NeedsYou);
    assert!(h.call.waits_for(1), "the turn is still the agent's");
    assert!(
        h.log
            .iter()
            .all(|command| !matches!(command, Command::Ask { turn: 2, .. }))
    );
    // Allowed in the session, the agent writes on.
    assert_eq!(h.sentence("Removed it."), [speak("Removed it.")]);
}

#[test]
fn talking_over_nexus_stops_the_voice_drops_the_queue_and_relays_the_next_turn() {
    let mut h = Harness::asked();
    h.sentence("First.");
    h.call.paused(1);
    h.run();
    h.sentence("Queued.");
    h.call.heard_words("wait please stop", T0);
    let hushed = h.run();
    assert!(hushed.contains(&Command::Hush));
    h.call.heard_turn("Wait, please stop.", T0);
    h.call.spoken(1, T0);
    assert!(
        h.run().iter().all(|command| !matches!(command, Command::Speak { .. })),
        "the queue is gone"
    );
    let timer = h
        .log
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::Later { timer, .. } => Some(*timer),
            _ => None,
        })
        .expect("the yield");
    h.call.fired(timer, T0 + YIELD_MS as i64);
    assert!(
        h.run().contains(&Command::Ask {
            turn: 3,
            words: "Wait, please stop.".into()
        }),
        "the next turn is relayed after the yield"
    );
    // The talked-over turn's prose and end change nothing.
    h.call.streamed(1, "Late.");
    h.call.relay_ended(1, Harness::said("Late end."), T0);
    assert!(h.run().is_empty());
    assert!(!h.call.waits_for(1));
}
