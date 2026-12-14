//! The hands-free call on a fake clock, as the web kit's tests drive the web's: the commands stand in for
//! the ears, the voice and the timers.

use super::*;
use crate::spoken::{answer, spoken_reply, write};

const T0: i64 = 1_000;

/// A call and the commands it gave, kept in order.
struct Harness {
    call: Call,
    log: Vec<Command>,
    clock: i64,
}

impl Harness {
    fn new() -> Harness {
        Harness {
            call: Call::new(T0),
            log: Vec::new(),
            clock: T0,
        }
    }

    /// The commands since the last look.
    fn run(&mut self) -> Vec<Command> {
        let commands = self.call.take_commands();
        self.log.extend(commands.iter().cloned());
        commands
    }

    fn last(&self) -> Option<&Command> {
        self.log.last()
    }

    fn asked(&self) -> Vec<String> {
        self.log
            .iter()
            .filter_map(|command| match command {
                Command::Ask { words, .. } => Some(words.clone()),
                _ => None,
            })
            .collect()
    }

    /// The last ask's turn.
    fn ask_turn(&self) -> u64 {
        self.log
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::Ask { turn, .. } => Some(*turn),
                _ => None,
            })
            .expect("an ask")
    }

    fn speak_turn(&self) -> u64 {
        self.log
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::Speak { turn, .. } => Some(*turn),
                _ => None,
            })
            .expect("speech")
    }

    fn opening(&self) -> u64 {
        self.log
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::Open { opening } => Some(*opening),
                _ => None,
            })
            .expect("an open")
    }

    /// The timer set last for `ms`.
    fn timer(&self, ms: u64) -> Timer {
        self.log
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::Later { timer, ms: at } if *at == ms => Some(*timer),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {ms} ms timer"))
    }

    fn fire(&mut self, ms: u64) {
        let timer = self.timer(ms);
        self.call.fired(timer, self.clock);
        self.run();
    }

    /// The ears open as asked.
    fn open(&mut self) {
        self.run();
        let opening = self.opening();
        self.call.ears_opened(opening, self.clock);
        self.run();
    }

    fn turn(&mut self, said: &str) {
        self.call.heard_turn(said, self.clock);
        self.run();
    }

    fn reply(&mut self, reply: VoiceReply) {
        let turn = self.ask_turn();
        self.call.answered(turn, reply, self.clock);
        self.run();
    }

    fn state(&self) -> VoiceState {
        self.call.state()
    }
}

/// A call that has opened its ears and listens.
fn listening() -> Harness {
    let mut h = Harness::new();
    h.call.start();
    h.open();
    h
}

/// A call speaking an answer to "Book the Uber.".
fn speaking() -> Harness {
    let mut h = listening();
    h.turn("Book the Uber.");
    h.reply(spoken_reply(vec![answer(
        "The Uber is about sixty four dollars, so it needs Face ID.",
    )]));
    assert_eq!(h.state(), VoiceState::Speaking);
    h
}

#[test]
fn it_opens_the_microphone_only_on_start_and_listens() {
    let mut h = Harness::new();
    assert!(h.run().is_empty());
    h.call.start();
    assert_eq!(h.run(), [Command::Open { opening: 1 }]);
    h.call.ears_opened(1, T0);
    assert_eq!(h.state(), VoiceState::Listening);
}

#[test]
fn it_shows_the_live_words_asks_the_turn_says_the_answer_and_listens_again() {
    let mut h = listening();
    h.call.heard_level(0.4, h.clock);
    assert_eq!(h.call.level, 0.4);
    h.call.heard_words("find a gift", h.clock);
    assert_eq!(h.call.heard, "find a gift");
    h.turn("Find a gift for Ana.");
    assert_eq!(h.asked(), ["Find a gift for Ana."]);
    assert_eq!(h.state(), VoiceState::Thinking);
    assert_eq!(h.call.level, 0.);
    h.reply(spoken_reply(vec![answer("On it. New watch: **Gift for Ana**.")]));
    assert_eq!(h.state(), VoiceState::Speaking);
    assert!(h.log.contains(&Command::Speak {
        turn: h.speak_turn(),
        text: "On it. New watch: Gift for Ana.".into()
    }));
    assert_eq!(h.call.said, "On it. New watch: Gift for Ana.");
    let turn = h.speak_turn();
    h.call.word(turn);
    assert_eq!(h.call.level, WORD_LEVEL);
    h.call.spoken(turn, h.clock);
    assert_eq!(h.state(), VoiceState::Listening);
}

#[test]
fn it_rests_on_needs_you_after_a_write_that_waits_and_listens_once_the_person_speaks() {
    let mut h = listening();
    h.turn("Tell them about Friday.");
    h.reply(spoken_reply(vec![write("Text Ana, Dev and Sam")]));
    let turn = h.speak_turn();
    h.call.spoken(turn, h.clock);
    assert_eq!(h.state(), VoiceState::NeedsYou);
    h.call.heard_words("and book", h.clock);
    assert_eq!(h.state(), VoiceState::Listening);
}

#[test]
fn it_ignores_words_while_it_thinks_so_one_turn_is_asked_at_a_time() {
    let mut h = listening();
    h.turn("First.");
    h.turn("Second.");
    assert_eq!(h.asked(), ["First."]);
}

#[test]
fn it_says_why_when_the_agent_does_not_answer_and_keeps_listening() {
    let mut h = listening();
    h.turn("Hello?");
    h.reply(VoiceReply::unanswered());
    assert_eq!(h.state(), VoiceState::Listening);
    assert_eq!(h.call.problem.as_deref(), Some(UNANSWERED_TEXT));
}

#[test]
fn a_late_answer_of_an_older_turn_changes_nothing() {
    let mut h = speaking();
    let old = h.speak_turn();
    h.call.interrupt();
    h.run();
    h.call.answered(old, spoken_reply(vec![answer("Stale.")]), h.clock);
    h.call.spoken(old, h.clock);
    assert_eq!(h.state(), VoiceState::Interrupted);
}

#[test]
fn talking_over_it_stops_at_once_yields_for_600_ms_then_listens() {
    let mut h = speaking();
    h.call.heard_words("wait no stop please", h.clock);
    h.run();
    assert_eq!(h.log[h.log.len() - 2], Command::Hush);
    assert_eq!(h.state(), VoiceState::Interrupted);
    // The voice's end of the turn it stopped changes nothing.
    let turn = h.speak_turn();
    h.call.spoken(turn, h.clock);
    assert_eq!(h.state(), VoiceState::Interrupted);
    h.fire(YIELD_MS);
    assert_eq!(h.state(), VoiceState::Listening);
}

#[test]
fn it_does_not_stop_for_its_own_voice_coming_back_through_the_microphone() {
    let mut h = speaking();
    h.call.heard_words("the uber is about sixty four", h.clock);
    h.turn("The Uber is about sixty four dollars.");
    assert_eq!(h.state(), VoiceState::Speaking);
    assert_eq!(h.asked(), ["Book the Uber."]);
}

#[test]
fn it_asks_the_turn_that_interrupted_it_once_the_yield_ends() {
    let mut h = speaking();
    h.turn("Actually make it Friday instead.");
    assert_eq!(h.state(), VoiceState::Interrupted);
    h.fire(YIELD_MS);
    assert_eq!(
        h.asked().last().map(String::as_str),
        Some("Actually make it Friday instead.")
    );
}

#[test]
fn it_stops_for_interrupt_and_a_typed_turn_is_asked() {
    let mut h = speaking();
    h.call.interrupt();
    h.run();
    assert_eq!(h.state(), VoiceState::Interrupted);
    h.fire(YIELD_MS);
    h.call.type_words("Thanks", h.clock);
    h.run();
    assert_eq!(h.asked().last().map(String::as_str), Some("Thanks"));
}

#[test]
fn a_typed_turn_stops_nexus_even_when_it_matches_what_it_says() {
    let mut h = speaking();
    h.call.type_words("about sixty four dollars", h.clock);
    h.run();
    assert_eq!(h.state(), VoiceState::Interrupted);
    h.fire(YIELD_MS);
    assert_eq!(h.asked().last().map(String::as_str), Some("about sixty four dollars"));
}

#[test]
fn mute_closes_the_microphone_lets_nexus_finish_then_rests_muted_and_unmute_opens_it_again() {
    let mut h = listening();
    h.turn("Book it.");
    h.reply(spoken_reply(vec![answer("Booked.")]));
    h.call.toggle_mute(h.clock);
    h.run();
    assert!(h.call.muted());
    assert_eq!(h.last(), Some(&Command::Close));
    assert_eq!(h.state(), VoiceState::Speaking);
    h.call.heard_words("ignored now because muted", h.clock);
    assert_eq!(h.state(), VoiceState::Speaking);
    let turn = h.speak_turn();
    h.call.spoken(turn, h.clock);
    assert_eq!(h.state(), VoiceState::Muted);
    h.call.toggle_mute(h.clock);
    h.run();
    assert!(matches!(h.last(), Some(Command::Open { .. })));
    h.open();
    assert_eq!(h.state(), VoiceState::Listening);
}

#[test]
fn a_refused_microphone_cant_hear_and_says_why() {
    let mut h = Harness::new();
    h.call.start();
    h.run();
    h.call.ears_failed(h.opening(), Problem::Denied);
    assert_eq!(h.state(), VoiceState::CantHear);
    assert!(h.call.problem.as_deref().unwrap_or_default().contains("microphone"));
}

#[test]
fn no_speech_service_says_voice_isnt_available() {
    let mut h = Harness::new();
    h.call.start();
    h.run();
    h.call.ears_failed(h.opening(), Problem::Unavailable);
    assert_eq!(h.state(), VoiceState::CantHear);
    assert_eq!(
        h.call.problem.as_deref(),
        Some("Voice isn't available here. Click Type.")
    );
}

#[test]
fn digital_silence_reads_as_cant_hear_and_recovers_when_sound_comes_back() {
    let mut h = listening();
    h.call.heard_level(0., h.clock);
    h.clock += CANT_HEAR_MS + 1;
    h.call.heard_level(0., h.clock);
    assert_eq!(h.state(), VoiceState::CantHear);
    assert_eq!(h.call.problem.as_deref(), Some(SILENT));
    h.call.heard_level(0.1, h.clock);
    assert_eq!(h.state(), VoiceState::Listening);
    assert_eq!(h.call.problem, None);
}

#[test]
fn a_lost_connection_offers_text_and_tries_again() {
    let mut h = listening();
    h.call.heard_lost();
    h.run();
    assert_eq!(h.state(), VoiceState::PoorConnection);
    assert_eq!(h.call.problem.as_deref(), Some(POOR_CONNECTION));
    h.fire(RETRY_MS);
    assert!(matches!(h.last(), Some(Command::Open { .. })));
    h.open();
    assert_eq!(h.state(), VoiceState::Listening);
}

#[test]
fn a_failed_first_open_is_a_poor_connection() {
    let mut h = Harness::new();
    h.call.start();
    h.run();
    h.call.ears_failed(h.opening(), Problem::Failed);
    h.run();
    assert_eq!(h.state(), VoiceState::PoorConnection);
    h.timer(RETRY_MS);
}

#[test]
fn an_ask_that_fails_offline_offers_text() {
    let mut h = listening();
    h.turn("Hello.");
    h.reply(VoiceReply::Problem {
        text: "offline".into(),
        offline: true,
    });
    assert_eq!(h.state(), VoiceState::PoorConnection);
    h.call.retry();
    assert_eq!(h.state(), VoiceState::Listening);
}

#[test]
fn ending_stops_everything_rests_on_ended_and_keeps_the_transcript_and_the_messages() {
    let pending = write("Text Ana");
    let mut h = listening();
    h.turn("Tell Ana about Friday.");
    h.reply(spoken_reply(vec![answer("Here's the text. Send it?"), pending.clone()]));
    h.clock += 240_000;
    h.call.end(h.clock);
    h.run();
    assert_eq!(h.last(), Some(&Command::Hush));
    assert!(h.log.contains(&Command::Close));
    assert_eq!(h.state(), VoiceState::Ended);
    let record = h.call.record().expect("a record");
    let who: Vec<Who> = record.turns.iter().map(|turn| turn.who).collect();
    assert_eq!(who, [Who::You, Who::Nexus]);
    assert!(record.messages.contains(&pending));
    assert_eq!(record.ended_at - record.started_at, 240_000);
    h.turn("Too late.");
    assert_eq!(h.asked().len(), 1);
}

#[test]
fn ending_waits_for_an_answer_still_coming_unspoken_so_it_lands_in_the_thread() {
    let mut h = listening();
    h.turn("What's happening with dinner?");
    let turn = h.ask_turn();
    h.call.end(h.clock);
    h.run();
    assert_eq!(h.call.record(), None, "the answer is still coming");
    h.call.answered(
        turn,
        spoken_reply(vec![answer("Booked: Nopa, Friday at 7:30.")]),
        h.clock,
    );
    h.run();
    let record = h.call.record().expect("a record");
    assert_eq!(
        record.turns.last().map(|turn| turn.text.as_str()),
        Some("Booked: Nopa, Friday at 7:30.")
    );
    assert!(!h.log.iter().any(|command| matches!(command, Command::Speak { .. })));
}

#[test]
fn it_ends_once() {
    let mut h = listening();
    h.call.end(h.clock);
    let first = h.call.record();
    h.run();
    h.call.end(h.clock + 5_000);
    assert!(h.run().is_empty());
    assert_eq!(h.call.record(), first);
}

#[test]
fn every_state_has_one_word() {
    assert_eq!(VoiceState::CantHear.word(), "Can't hear you");
    assert_eq!(VoiceState::PoorConnection.word(), "Poor connection");
    assert_eq!(VoiceState::NeedsYou.word(), "Needs you");
}

/// A long answer, as the person heard it the day Nexus talked to itself.
const POINCARE: &str = "The Poincaré conjecture says that every simply connected, closed three-dimensional \
    manifold is a sphere. Grigori Perelman proved it in 2002 and 2003. He used Richard Hamilton's Ricci flow, \
    with surgery, and he turned down the Fields Medal.";

/// A call that just said [`POINCARE`] and whose voice stopped at `h.clock`.
fn just_said_a_long_answer() -> Harness {
    let mut h = listening();
    h.turn("How was the Poincaré conjecture proved?");
    h.reply(spoken_reply(vec![answer(POINCARE)]));
    let turn = h.speak_turn();
    h.call.spoken(turn, h.clock);
    h.run();
    assert_eq!(h.state(), VoiceState::Listening);
    h
}

#[test]
fn its_own_answer_heard_after_the_voice_stopped_is_not_asked() {
    let mut h = just_said_a_long_answer();
    // AssemblyAI ends the turn on silence: the tail of the answer arrives after the voice stopped.
    h.clock += 800;
    h.turn("2003. He used Richard Hamilton's Ricci flow, with surgery, and the Fields Medal.");
    assert_eq!(h.asked(), ["How was the Poincaré conjecture proved?"]);
    assert_eq!(h.state(), VoiceState::Listening);
}

#[test]
fn its_own_words_heard_after_the_voice_stopped_do_not_show_as_yours() {
    let mut h = just_said_a_long_answer();
    h.clock += 800;
    h.call
        .heard_words("2003 he used richard hamilton's ricci flow", h.clock);
    assert_eq!(h.call.heard, "How was the Poincaré conjecture proved?");
    assert_eq!(h.state(), VoiceState::Listening);
}

#[test]
fn a_new_question_right_after_the_answer_is_asked() {
    let mut h = just_said_a_long_answer();
    h.clock += 300;
    h.call.heard_words("what about dimension four", h.clock);
    assert_eq!(h.call.heard, "what about dimension four");
    h.turn("What about dimension four?");
    assert_eq!(h.asked().last().map(String::as_str), Some("What about dimension four?"));
    assert_eq!(h.state(), VoiceState::Thinking);
}

#[test]
fn its_own_words_while_it_speaks_neither_stop_it_nor_show_as_yours() {
    let mut h = listening();
    h.turn("How was the Poincaré conjecture proved?");
    h.reply(spoken_reply(vec![answer(POINCARE)]));
    h.call.heard_words("grigori perelman proved it in 2002", h.clock);
    assert_eq!(h.state(), VoiceState::Speaking);
    assert_eq!(h.call.heard, "How was the Poincaré conjecture proved?");
    // The person talks over it: it stops, and their words are theirs from then on.
    h.call.heard_words("wait who was hamilton", h.clock);
    h.run();
    assert_eq!(h.state(), VoiceState::Interrupted);
    h.call.heard_words("wait who was hamilton then", h.clock);
    assert_eq!(h.call.heard, "wait who was hamilton then");
}

#[test]
fn the_turn_open_while_it_spoke_stays_its_echo_until_it_ends() {
    let mut h = listening();
    h.turn("How was the Poincaré conjecture proved?");
    h.reply(spoken_reply(vec![answer(POINCARE)]));
    // The ears' turn opens on the answer while the voice speaks, and ends well after the voice stops.
    h.call.heard_words("he used richard hamilton's", h.clock);
    let turn = h.speak_turn();
    h.call.spoken(turn, h.clock);
    h.clock += ECHO_TAIL_MS + 1_000;
    h.turn("He used Richard Hamilton's Ricci flow, with surgery.");
    assert_eq!(h.asked().len(), 1);
    // That turn ended: past the tail, the next one is the person's.
    h.turn("He used Ricci flow, with surgery?");
    assert_eq!(h.asked().len(), 2);
}

#[test]
fn past_the_tail_its_words_are_the_persons_again() {
    let mut h = just_said_a_long_answer();
    h.clock += ECHO_TAIL_MS;
    h.turn("And the Fields Medal.");
    assert_eq!(h.asked().last().map(String::as_str), Some("And the Fields Medal."));
}

/// The commands of one kind the call gave for `turn`'s voice, in order: `Speak` and `More` by their text, `Finish` as
/// "|".
fn voiced(h: &Harness) -> Vec<String> {
    h.log
        .iter()
        .filter_map(|command| match command {
            Command::Speak { text, .. } | Command::More { text, .. } => Some(text.clone()),
            Command::Finish { .. } => Some("|".into()),
            _ => None,
        })
        .collect()
}

/// A call whose answer to "Book the Uber." streams: its first sentence is being said.
fn streaming() -> Harness {
    let mut h = listening();
    h.turn("Book the Uber.");
    let turn = h.ask_turn();
    h.call.streamed(turn, "Sure.");
    h.run();
    assert_eq!(h.state(), VoiceState::Speaking, "the first sentence speaks at once");
    h
}

#[test]
fn a_streamed_answer_speaks_its_first_sentence_at_once_and_the_rest_after_it() {
    let mut h = streaming();
    let turn = h.ask_turn();
    h.call.streamed(turn, "The Uber is about sixty four dollars.");
    h.run();
    assert_eq!(voiced(&h), ["Sure.", "The Uber is about sixty four dollars."]);
    // The agent is done: what the stream had not said yet follows, then the voice may end.
    h.reply(spoken_reply(vec![
        answer("Sure. The Uber is about **sixty four** dollars."),
        write("Book the Uber"),
    ]));
    assert_eq!(
        voiced(&h),
        [
            "Sure.",
            "The Uber is about sixty four dollars.",
            "Book the Uber. That needs your approval in the thread.",
            "|"
        ]
    );
    assert_eq!(h.state(), VoiceState::Speaking);
    h.call.spoken(turn, h.clock);
    assert_eq!(h.state(), VoiceState::NeedsYou);
    // The reply lands once: one Nexus turn, and its write.
    h.call.end(h.clock);
    let record = h.call.record().expect("a record");
    assert_eq!(record.turns.iter().filter(|turn| turn.who == Who::Nexus).count(), 1);
    assert_eq!(record.messages.len(), 2);
}

#[test]
fn a_final_answer_the_agent_rewrote_lands_whole_but_the_voice_keeps_what_it_said() {
    let mut h = streaming();
    h.reply(spoken_reply(vec![answer("Booked it for Friday instead.")]));
    assert_eq!(voiced(&h), ["Sure.", "|"], "nothing of the new text is said");
    h.call.end(h.clock);
    let record = h.call.record().expect("a record");
    assert_eq!(
        record.turns.last().map(|turn| turn.text.as_str()),
        Some("Booked it for Friday instead."),
        "the thread keeps the final answer"
    );
}

#[test]
fn the_caption_and_the_echo_keep_only_the_words_the_voice_began() {
    let mut h = streaming();
    let turn = h.ask_turn();
    h.call.streamed(turn, "The Uber is about sixty four dollars.");
    h.run();
    assert_eq!(
        h.call.caption(),
        ("Sure. The Uber is about sixty four dollars.", None),
        "no word timing yet"
    );
    h.call.progress(turn, 0);
    assert_eq!(h.call.caption(), ("", None), "nothing shows before the first word");
    h.call.progress(turn, 3);
    let (shown, current) = h.call.caption();
    assert_eq!(shown, "Sure. The Uber");
    assert_eq!(current.map(|word| &h.call.said[word]), Some("Uber"));
    // The microphone hearing words not said yet is the person, not the echo.
    h.call.heard_words("about sixty four dollars", h.clock);
    h.run();
    assert_eq!(h.state(), VoiceState::Interrupted);
    assert!(h.log.contains(&Command::Hush));
    assert_eq!(
        h.call.caption(),
        ("Sure. The Uber", None),
        "the caption keeps the words said"
    );
}

#[test]
fn its_own_words_already_said_are_its_echo() {
    let mut h = streaming();
    let turn = h.ask_turn();
    h.call.streamed(turn, "The Uber is about sixty four dollars.");
    h.call.progress(turn, 7);
    h.call.heard_words("the uber is about sixty", h.clock);
    assert_eq!(h.state(), VoiceState::Speaking);
}

#[test]
fn talking_over_a_streaming_answer_drops_what_is_queued_and_its_reply_still_lands() {
    let mut h = streaming();
    let turn = h.ask_turn();
    h.call.interrupt();
    h.run();
    assert_eq!(h.state(), VoiceState::Interrupted);
    // Sentences still streaming for the turn it stopped are not said.
    h.call.streamed(turn, "The Uber is about sixty four dollars.");
    h.run();
    assert_eq!(voiced(&h), ["Sure."]);
    // Its reply lands in the thread, unspoken.
    h.call
        .answered(turn, spoken_reply(vec![write("Book the Uber")]), h.clock);
    h.run();
    assert_eq!(voiced(&h), ["Sure."]);
    h.fire(YIELD_MS);
    h.call.end(h.clock);
    let record = h.call.record().expect("a record");
    assert_eq!(record.messages.len(), 1);
}

#[test]
fn ending_while_an_answer_streams_waits_for_it_unspoken() {
    let mut h = streaming();
    let turn = h.ask_turn();
    h.call.end(h.clock);
    h.run();
    assert!(h.log.contains(&Command::Hush));
    assert_eq!(h.call.record(), None, "the answer is still coming");
    h.call
        .answered(turn, spoken_reply(vec![answer("Sure. Booked.")]), h.clock);
    h.run();
    assert!(h.call.record().is_some());
    assert_eq!(voiced(&h), ["Sure."]);
}

#[test]
fn a_whole_answer_is_spoken_and_finished_at_once() {
    let h = speaking();
    assert_eq!(
        voiced(&h),
        ["The Uber is about sixty four dollars, so it needs Face ID.", "|"]
    );
}
