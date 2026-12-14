use std::cell::{Cell, RefCell};
use std::rc::Rc;

use futures::channel::oneshot;

use super::*;
use crate::speaker::best_voice;

#[test]
fn each_sentence_is_its_own_piece_and_a_long_one_is_cut_at_a_word_boundary() {
    assert_eq!(
        pieces("Sure. The build passed on main, and the deploy went out. Anything else?"),
        [
            "Sure.",
            "The build passed on main, and the deploy went out.",
            "Anything else?"
        ]
    );
    let text = vec!["abcdefghi"; 60].join(" "); // 599 characters, no stop, no clause mark.
    let cut = pieces(&text);
    assert_eq!(cut.len(), 2);
    assert!(cut[0].encode_utf16().count() <= MAX_PIECE);
    assert!(cut[0].ends_with("abcdefghi") && cut[1].starts_with("abcdefghi"));
    assert_eq!(cut.join(" "), text);
    assert_eq!(
        pieces(&"é".repeat(700))
            .iter()
            .map(|piece| piece.chars().count())
            .collect::<Vec<_>>(),
        [500, 200],
        "a word longer than the limit is cut hard on a char boundary"
    );
    assert!(pieces("  \n\n ").is_empty());
}

#[test]
fn only_a_missing_key_or_used_up_minutes_keep_the_system_voice_for_the_call() {
    assert_eq!(Refusal::from_status(402), Refusal::UsedUp);
    assert_eq!(Refusal::from_status(503), Refusal::NotConfigured);
    assert_eq!(Refusal::from_status(502), Refusal::Upstream);
    assert_eq!(Refusal::from_status(400), Refusal::BadText);
    assert_eq!(Refusal::from_status(429), Refusal::Status(429));
    assert!(Refusal::UsedUp.for_the_call());
    assert!(Refusal::NotConfigured.for_the_call());
    for refusal in [
        Refusal::Upstream,
        Refusal::BadText,
        Refusal::Status(429),
        Refusal::Failed,
    ] {
        assert!(!refusal.for_the_call(), "{refusal:?}");
    }
}

#[test]
fn a_sentence_asks_for_word_timings_with_the_sentences_around_it() {
    let ask = SpeechAsk {
        text: "Two.".into(),
        previous: Some("One.".into()),
        next: None,
    };
    assert_eq!(
        ask.body(),
        serde_json::json!({ "text": "Two.", "timestamps": true, "previous_text": "One." })
    );
}

#[test]
fn the_gateway_answers_json_with_timings_or_the_bare_mp3() {
    let json = serde_json::json!({
        "audio": "AQID", "content_type": "audio/mpeg",
        "words": [{ "text": "Hi", "start": 0.0, "end": 0.2 }, { "text": "there.", "start": 0.25, "end": 0.6 }],
    });
    let speech = read_speech("application/json; charset=utf-8", json.to_string().as_bytes()).expect("speech");
    assert_eq!(speech.audio, [1, 2, 3]);
    assert_eq!(
        speech.words.iter().map(|word| word.start).collect::<Vec<_>>(),
        [0., 0.25]
    );
    // Today's Gateway: the MP3 itself.
    assert_eq!(
        read_speech("audio/mpeg", &[9, 8]),
        Ok(Speech {
            audio: vec![9, 8],
            words: Vec::new()
        })
    );
    assert_eq!(read_speech("application/json", b"{}"), Err(Refusal::Failed));
}

#[test]
fn the_meter_reads_speech_as_a_level() {
    assert_eq!(meter(0.), 1.);
    assert_eq!(meter(-25.), 0.5);
    assert_eq!(meter(-160.), 0.);
    assert_eq!(meter(f32::NEG_INFINITY), 0.);
}

/// What the fakes saw.
#[derive(Default)]
struct Seen {
    asked: Vec<SpeechAsk>,
    answers: Vec<oneshot::Sender<Result<Speech, Refusal>>>,
    /// Each sound loaded, by its first byte: when it was started (after how long), and whether it was stopped.
    started: Vec<(u8, f64)>,
    stopped: Vec<u8>,
    system: Vec<String>,
}

/// A clock the fake sounds play on, in seconds.
type Clock = Rc<Cell<f64>>;

/// A sound of `length` seconds: it plays from when it was started until its end on the clock.
struct FakeSound {
    id: u8,
    length: f64,
    began: Option<f64>,
    stopped: bool,
    clock: Clock,
    seen: Rc<RefCell<Seen>>,
}

impl Sound for FakeSound {
    fn start(&mut self, after: f64) -> bool {
        self.began = Some(self.clock.get() + after);
        self.seen.borrow_mut().started.push((self.id, after));
        true
    }
    fn playing(&self) -> bool {
        !self.stopped && self.began.is_some_and(|began| self.clock.get() < began + self.length)
    }
    fn stop(&mut self) {
        self.stopped = true;
        self.seen.borrow_mut().stopped.push(self.id);
    }
    fn duration(&self) -> f64 {
        self.length
    }
    fn position(&self) -> f64 {
        self.began
            .map_or(0., |began| (self.clock.get() - began).clamp(0., self.length))
    }
    fn loudness(&self) -> Option<f32> {
        Some(0.5)
    }
}

struct FakeSystem(Rc<RefCell<Seen>>, Rc<Cell<bool>>);

impl Speaker for FakeSystem {
    fn speak(&mut self, text: &str) -> bool {
        self.0.borrow_mut().system.push(text.to_string());
        self.1.set(true);
        true
    }
    fn stop(&mut self) {
        self.1.set(false);
    }
    fn speaking(&self) -> bool {
        self.1.get()
    }
}

/// A voice on fakes: what they saw, the clock, and whether the system voice speaks. Each sound lasts 1 s.
fn fake() -> (GatewayVoice, Rc<RefCell<Seen>>, Clock, Rc<Cell<bool>>) {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let clock: Clock = Rc::new(Cell::new(0.));
    let system_speaking = Rc::new(Cell::new(false));
    let say: Say = Rc::new({
        let seen = seen.clone();
        move |ask| {
            let (out, answer) = oneshot::channel();
            let mut seen = seen.borrow_mut();
            seen.asked.push(ask);
            seen.answers.push(out);
            Fetching::new(answer, None)
        }
    });
    let load: Load = Box::new({
        let (seen, clock) = (seen.clone(), clock.clone());
        move |bytes| {
            Some(Box::new(FakeSound {
                id: bytes[0],
                length: 1.,
                began: None,
                stopped: false,
                clock: clock.clone(),
                seen: seen.clone(),
            }))
        }
    });
    let system = Box::new(FakeSystem(seen.clone(), system_speaking.clone()));
    (GatewayVoice::new(say, load, system), seen, clock, system_speaking)
}

fn answer(seen: &Rc<RefCell<Seen>>, piece: usize, said: Result<Speech, Refusal>) {
    let out = std::mem::replace(&mut seen.borrow_mut().answers[piece], oneshot::channel().0);
    out.send(said).ok();
}

fn mp3(id: u8) -> Result<Speech, Refusal> {
    Ok(Speech {
        audio: vec![id],
        words: Vec::new(),
    })
}

fn asked(seen: &Rc<RefCell<Seen>>) -> Vec<String> {
    seen.borrow().asked.iter().map(|ask| ask.text.clone()).collect()
}

#[test]
fn the_first_sentence_plays_while_the_next_is_fetched_and_they_play_back_to_back() {
    let (mut voice, seen, clock, _) = fake();
    assert!(voice.speak("One."));
    assert_eq!(asked(&seen), ["One."], "the first sentence goes at once");
    voice.more("Two is here.");
    voice.more("Three is last.");
    voice.close();
    assert_eq!(
        asked(&seen),
        ["One.", "Two is here."],
        "the next one is fetched while the first is"
    );
    assert_eq!(seen.borrow().asked[1].previous.as_deref(), Some("One."));
    assert_eq!(seen.borrow().asked[1].next, None, "sentence 3 was not written yet");

    answer(&seen, 0, mp3(1));
    assert!(voice.speaking());
    assert_eq!(seen.borrow().started, [(1, 0.)], "sentence 1 plays as soon as it came");
    answer(&seen, 1, mp3(2));
    assert!(voice.speaking());
    assert_eq!(asked(&seen).len(), 3, "sentence 3 is fetched as a slot frees");
    assert_eq!(seen.borrow().started.len(), 1, "sentence 2 waits for 1 to end");

    // Near the end of sentence 1, sentence 2 is scheduled to start as it ends: no gap.
    clock.set(0.95);
    assert!(voice.speaking());
    let started = seen.borrow().started.clone();
    assert_eq!(started.len(), 2);
    assert_eq!(started[1].0, 2);
    assert!((started[1].1 - 0.05).abs() < 1e-9, "{started:?}");

    answer(&seen, 2, mp3(3));
    clock.set(2.0);
    assert!(voice.speaking());
    clock.set(2.96);
    assert!(voice.speaking());
    clock.set(4.);
    assert!(!voice.speaking(), "done after the last sentence, once closed");
}

#[test]
fn an_open_utterance_waits_for_more_until_it_is_closed() {
    let (mut voice, seen, clock, _) = fake();
    voice.speak("One.");
    answer(&seen, 0, mp3(1));
    voice.speaking();
    clock.set(2.);
    assert!(voice.speaking(), "the answer still streams: the voice waits");
    voice.more("Two.");
    answer(&seen, 1, mp3(2));
    assert!(voice.speaking());
    assert_eq!(seen.borrow().started.last(), Some(&(2, 0.)));
    voice.close();
    clock.set(3.5);
    assert!(!voice.speaking());
}

#[test]
fn the_caption_follows_the_players_clock_or_the_gateways_timings() {
    let (mut voice, seen, clock, _) = fake();
    // Bare MP3: "I booked it." spreads over its 1 s by characters (2, 7 and 4 of 13): its words start at 0, 0.15
    // and 0.69 s.
    voice.speak("I booked it.");
    voice.more("All done now.");
    voice.close();
    answer(&seen, 0, mp3(1));
    voice.speaking();
    let words = |voice: &GatewayVoice| voice.progress().words;
    assert_eq!(words(&voice), Some(1));
    clock.set(0.2);
    assert_eq!(words(&voice), Some(2));
    clock.set(0.7);
    assert_eq!(words(&voice), Some(3));
    assert_eq!(
        voice.progress().loudness,
        Some(0.5),
        "the ring follows the player's meter"
    );
    // Sentence 2 came with word timings: its words show when the Gateway says they start.
    let timing = |start: f64| reveal::WordTime {
        text: String::new(),
        start,
        end: start + 0.1,
    };
    answer(
        &seen,
        1,
        Ok(Speech {
            audio: vec![2],
            words: vec![timing(0.1), timing(0.5), timing(0.8)],
        }),
    );
    clock.set(1.0);
    voice.speaking();
    assert_eq!(words(&voice), Some(3), "its first word has not begun");
    clock.set(1.5);
    assert_eq!(words(&voice), Some(5));
    clock.set(1.85);
    assert_eq!(words(&voice), Some(6));
}

#[test]
fn stop_ends_playback_drops_the_queue_and_cancels_the_fetches() {
    let (mut voice, seen, _, _) = fake();
    voice.speak("One. Two. Three. Four.");
    answer(&seen, 0, mp3(1));
    assert!(voice.speaking());
    voice.stop();
    assert_eq!(seen.borrow().stopped, [1]);
    assert!(!voice.speaking());
    assert!(seen.borrow().answers[1].is_canceled(), "the next fetch is cancelled");
    assert_eq!(asked(&seen).len(), 3, "the queued sentence is never asked");
    voice.more("Five.");
    assert_eq!(asked(&seen).len(), 3, "a stopped voice takes no more");
}

#[test]
fn a_bad_gateway_says_the_rest_with_the_system_voice_for_this_answer_only() {
    let (mut voice, seen, clock, system) = fake();
    voice.speak("One. Two is here. Three is last.");
    voice.close();
    answer(&seen, 0, mp3(1));
    voice.speaking();
    answer(&seen, 1, Err(Refusal::Upstream));
    assert!(voice.speaking());
    assert!(seen.borrow().system.is_empty(), "sentence 1 still plays");
    clock.set(1.5);
    assert!(voice.speaking());
    assert_eq!(seen.borrow().system, ["Two is here. Three is last."]);
    system.set(false);
    assert!(!voice.speaking());

    // The next answer tries the Gateway again.
    voice.speak("Hello.");
    assert_eq!(asked(&seen).last().unwrap(), "Hello.");
}

#[test]
fn a_missing_key_keeps_the_system_voice_for_the_call_and_streams_to_it() {
    let (mut voice, seen, _, system) = fake();
    voice.speak("One. Two.");
    answer(&seen, 0, Err(Refusal::NotConfigured));
    assert!(voice.speaking());
    assert_eq!(seen.borrow().system, ["One. Two."]);
    voice.more("Three.");
    voice.close();
    system.set(false);
    assert!(voice.speaking(), "what came while it spoke follows");
    assert_eq!(seen.borrow().system.last().unwrap(), "Three.");
    system.set(false);
    assert!(!voice.speaking());

    assert!(voice.speak("Hello."));
    assert_eq!(asked(&seen).len(), 2, "the Gateway is not asked again this call");
    assert_eq!(seen.borrow().system.last().unwrap(), "Hello.");
}

fn voices(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(id, locale)| (id.to_string(), locale.to_string()))
        .collect()
}

#[test]
fn the_system_voice_takes_the_best_english_voice_installed() {
    let compact = (
        "com.apple.voice.compact.en-US.Samantha".to_string(),
        "en_US".to_string(),
    );
    let installed = voices(&[
        ("com.apple.voice.compact.en-US.Samantha", "en_US"),
        ("com.apple.voice.enhanced.en-GB.Daniel", "en_GB"),
        ("com.apple.voice.enhanced.en-US.Evan", "en_US"),
        ("com.apple.voice.premium.fr-FR.Thomas", "fr_FR"),
        ("com.apple.speech.synthesis.voice.Bells", "en_US"),
    ]);
    assert_eq!(
        best_voice(&compact, &installed).as_deref(),
        Some("com.apple.voice.enhanced.en-US.Evan")
    );
    let mut with_premium = installed.clone();
    // The default's own English comes first, as on the phone; then premium before enhanced.
    with_premium.push(("com.apple.voice.premium.en-AU.Lee".into(), "en_AU".into()));
    assert_eq!(
        best_voice(&compact, &with_premium).as_deref(),
        Some("com.apple.voice.enhanced.en-US.Evan")
    );
    with_premium.push(("com.apple.voice.premium.en-US.Zoe".into(), "en_US".into()));
    assert_eq!(
        best_voice(&compact, &with_premium).as_deref(),
        Some("com.apple.voice.premium.en-US.Zoe")
    );

    // Only compact voices: keep the default. A default already enhanced is the person's choice.
    assert_eq!(best_voice(&compact, &installed[..1]), None);
    let chosen = ("com.apple.voice.enhanced.en-GB.Daniel".to_string(), "en_GB".to_string());
    assert_eq!(best_voice(&chosen, &with_premium), None);
}
