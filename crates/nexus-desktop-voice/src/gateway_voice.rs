//! Nexus's voice from the Gateway: ElevenLabs says the answer (`POST /v1/chat/voice-speech`), one sentence at a time,
//! so the voice starts as soon as the first sentence is written. Sentences come with [`Speaker::speak`] and
//! [`Speaker::more`] while the answer streams. At most [`AHEAD`] are fetched at once, in order, each with the sentence
//! before and after it so the voice keeps one tone. A sentence's MP3 plays through AVFoundation's `AVAudioPlayer`; the
//! next one is decoded while it plays and starts as it ends, with no gap.
//!
//! The Gateway may send word timings with the audio (JSON) or the bare MP3. The caption follows the timings, or else
//! the sentence's words spread over the audio's length by characters (`reveal.rs`). The player's meter gives the
//! voice's loudness for the mark's ring.
//!
//! When the Gateway refuses a sentence, the system voice (`speaker.rs`) says the rest of the answer. A 503 (no
//! ElevenLabs key) or a 402 (the voice minutes are used up) keeps the system voice for the rest of the call.
//!
//! The pane polls [`Speaker::speaking`] on the main thread: each poll also moves the sentences on, so nothing here needs
//! a task of its own. The fetches run on the Gateway's runtime; dropping one cancels it.

use nexus_task::SpawnBoxed;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Instant;

use futures::channel::oneshot;
use serde::Deserialize;

use super::reveal::{self, WordTime};
use super::speaker::{Progress, Speaker};

/// The longest piece, in UTF-16 units: the Gateway's limit, counted the way the web counts it.
pub const MAX_PIECE: usize = nexus_client::chat::VOICE_SPEECH_MAX_CHARS;
/// Sentences fetched at once, the one playing not counted.
pub const AHEAD: usize = 2;
/// The next sentence starts when the one playing has this little left, in seconds: about two polls.
pub const LEAD: f64 = 0.07;

/// Why the Gateway did not say a piece.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    /// 402: the voice minutes or the balance are used up, or the bill is past due.
    UsedUp,
    /// 503: the Gateway has no ElevenLabs key.
    NotConfigured,
    /// 502: ElevenLabs refused or did not answer.
    Upstream,
    /// 400: the text was empty or too long.
    BadText,
    /// Any other status, such as 429.
    Status(u16),
    /// No answer: the network, a signed-out account, or audio that would not play.
    Failed,
}

impl Refusal {
    pub fn from_status(status: u16) -> Refusal {
        match status {
            402 => Refusal::UsedUp,
            503 => Refusal::NotConfigured,
            502 => Refusal::Upstream,
            400 => Refusal::BadText,
            status => Refusal::Status(status),
        }
    }

    /// Whether the system voice says the rest of the call, not only the rest of this answer.
    pub fn for_the_call(self) -> bool {
        matches!(self, Refusal::UsedUp | Refusal::NotConfigured)
    }
}

/// What one sentence is said with: its text, and the sentences around it for the voice's tone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpeechAsk {
    pub text: String,
    pub previous: Option<String>,
    pub next: Option<String>,
}

impl SpeechAsk {
    /// The request's JSON: word timings asked for, and the sentences around it when known.
    pub fn body(&self) -> serde_json::Value {
        let mut body = serde_json::json!({ "text": self.text, "timestamps": true });
        if let Some(previous) = &self.previous {
            body["previous_text"] = previous.as_str().into();
        }
        if let Some(next) = &self.next {
            body["next_text"] = next.as_str().into();
        }
        body
    }
}

/// One sentence said: its MP3, and its words' times when the Gateway sent them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Speech {
    pub audio: Vec<u8>,
    pub words: Vec<WordTime>,
}

#[derive(Deserialize)]
struct Timed {
    audio: String,
    #[serde(default)]
    words: Vec<WordTime>,
}

/// The Gateway's answer as speech: JSON with the audio in base64 and the word timings, or the bare MP3.
pub fn read_speech(content_type: &str, body: &[u8]) -> Result<Speech, Refusal> {
    if !content_type.trim_start().starts_with("application/json") {
        return Ok(Speech {
            audio: body.to_vec(),
            words: Vec::new(),
        });
    }
    use base64::Engine as _;
    let timed: Timed = serde_json::from_slice(body).map_err(|_| Refusal::Failed)?;
    let audio = base64::engine::general_purpose::STANDARD
        .decode(timed.audio.trim())
        .map_err(|_| Refusal::Failed)?;
    Ok(Speech {
        audio,
        words: timed.words,
    })
}

/// One sentence being fetched: its speech when it comes. Dropping it cancels the fetch.
pub struct Fetching {
    answer: oneshot::Receiver<Result<Speech, Refusal>>,
    _cancel: Option<Box<dyn Send>>,
}

impl Fetching {
    pub fn new(answer: oneshot::Receiver<Result<Speech, Refusal>>, cancel: Option<Box<dyn Send>>) -> Fetching {
        Fetching {
            answer,
            _cancel: cancel,
        }
    }

    /// A fetch already answered with `refusal`.
    pub fn refused(refusal: Refusal) -> Fetching {
        let (out, answer) = oneshot::channel();
        // The receiver is right here: the send cannot fail.
        out.send(Err(refusal)).ok();
        Fetching::new(answer, None)
    }

    /// The answer if it came, `None` while it is still coming.
    fn poll(&mut self) -> Option<Result<Speech, Refusal>> {
        match self.answer.try_recv() {
            Ok(answer) => answer,
            Err(oneshot::Canceled) => Some(Err(Refusal::Failed)),
        }
    }
}

/// Fetch one sentence's speech.
pub type Say = Rc<dyn Fn(SpeechAsk) -> Fetching>;

/// Aborts its task when dropped.
struct Abort(tokio::task::AbortHandle);

impl Drop for Abort {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Fetch `ask`'s speech from the Gateway on `runtime`.
pub fn fetch(runtime: &tokio::runtime::Handle, client: nexus_client::Client, ask: SpeechAsk) -> Fetching {
    let (out, answer) = oneshot::channel();
    let task = runtime.spawn_boxed(async move {
        let body = serde_json::to_vec(&ask.body()).unwrap_or_default();
        let said = client
            .exchange(
                nexus_client::Method::POST,
                nexus_client::chat::VOICE_SPEECH,
                &[("accept".to_string(), "application/json, audio/mpeg".to_string())],
                Some(body.into()),
            )
            .await;
        let said = match said {
            Ok(exchange) if (200..300).contains(&exchange.status) => {
                let content_type = exchange
                    .headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
                    .map(|(_, value)| value.as_str())
                    .unwrap_or_default();
                read_speech(content_type, &exchange.body)
            }
            Ok(exchange) => Err(Refusal::from_status(exchange.status)),
            Err(_) => Err(Refusal::Failed),
        };
        // A voice that stopped no longer listens.
        out.send(said).ok();
    });
    Fetching::new(answer, Some(Box::new(Abort(task.abort_handle()))))
}

/// `sentence` in parts of at most `max` units, each cut at the last space when one falls in its second half
/// (`answer-text.ts`'s `speechChunks`), else at `max`.
pub fn cut(sentence: &str, max: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = sentence.trim();
    while units(rest) > max {
        // The longest prefix that fits, on a char boundary.
        let mut fit = 0;
        let mut used = 0;
        for (at, char) in rest.char_indices() {
            if used + char.len_utf16() > max {
                break;
            }
            used += char.len_utf16();
            fit = at + char.len_utf8();
        }
        let end = match rest[..fit].rfind(' ') {
            Some(space) if units(&rest[..space]) > max / 2 => space,
            _ => fit,
        };
        parts.push(rest[..end].trim_end().to_string());
        rest = rest[end..].trim_start();
    }
    if !rest.is_empty() {
        parts.push(rest.to_string());
    }
    parts
}

/// UTF-16 units: the length the Gateway's limit counts.
fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The pieces the Gateway says for `text`: its sentences, each cut to the limit. No piece is empty.
pub fn pieces(text: &str) -> Vec<String> {
    super::sentences::split(text)
        .iter()
        .flat_map(|sentence| cut(sentence, MAX_PIECE))
        .collect()
}

/// One sentence's audio, loaded.
pub trait Sound {
    /// Start playing `after` seconds from now; false when it cannot.
    fn start(&mut self, after: f64) -> bool;
    /// Whether it plays, or waits to start.
    fn playing(&self) -> bool;
    fn stop(&mut self);
    /// Its length, and how far it played, in seconds.
    fn duration(&self) -> f64;
    fn position(&self) -> f64;
    /// Its loudness now, 0 to 1, when it can be measured.
    fn loudness(&self) -> Option<f32> {
        None
    }
}

/// Load MP3 bytes to play; `None` when they cannot play.
pub type Load = Box<dyn Fn(Vec<u8>) -> Option<Box<dyn Sound>>>;

/// The player's meter, in dB (0 is the loudest), as a level from 0 to 1: speech sits around -20 dB.
pub fn meter(db: f32) -> f32 {
    if !db.is_finite() {
        return 0.;
    }
    ((db + 50.) / 50.).clamp(0., 1.)
}

/// The Gateway's voice, with the system voice to fall back on.
pub fn voice(say: Say, system: Box<dyn Speaker>) -> Box<dyn Speaker> {
    Box::new(GatewayVoice::new(say, Box::new(player::load), system))
}

pub struct GatewayVoice {
    say: Say,
    load: Load,
    run: RefCell<Run>,
}

/// A sentence loaded or playing, with when each of its words starts.
struct Playing {
    sound: Box<dyn Sound>,
    text: String,
    starts: Option<Vec<f64>>,
    words: usize,
}

impl Playing {
    fn new(sound: Box<dyn Sound>, text: String, timings: &[WordTime]) -> Playing {
        Playing {
            starts: reveal::timed(&text, timings),
            words: reveal::word_count(&text),
            sound,
            text,
        }
    }

    /// The words begun on the player's clock.
    fn begun(&mut self) -> usize {
        if self.starts.is_none() {
            // The bare MP3: its words spread over its real length, known once it loaded.
            self.starts = Some(reveal::spread(&self.text, self.sound.duration()));
        }
        reveal::begun(self.starts.as_deref().unwrap_or_default(), self.sound.position())
    }

    fn left(&self) -> f64 {
        (self.sound.duration() - self.sound.position()).max(0.)
    }
}

struct Run {
    system: Box<dyn Speaker>,
    /// An utterance is under way.
    active: bool,
    /// More sentences may come for it.
    open: bool,
    /// The Gateway refused for the call (503, 402): the system voice says every answer.
    system_only: bool,
    /// The Gateway refused this answer: the system voice says the rest.
    fallen: bool,
    /// Sentences not fetched yet.
    queue: VecDeque<String>,
    /// Sentences being fetched, in order.
    fetching: VecDeque<(String, Fetching)>,
    /// The last sentence asked for, sent as the next one's `previous_text`.
    asked: Option<String>,
    current: Option<Playing>,
    /// The next sentence, loaded, waiting for the current one to end.
    next: Option<Playing>,
    /// The words of the sentences already said.
    said: usize,
    /// For the system voice: what it waits to say, and the words of what it says now.
    system_queue: Vec<String>,
    system_words: usize,
    system_speaking: bool,
    first_bytes: Option<Instant>,
    first_sound: Option<Instant>,
}

impl Run {
    fn new(system: Box<dyn Speaker>) -> Run {
        Run {
            system,
            active: false,
            open: false,
            system_only: false,
            fallen: false,
            queue: VecDeque::new(),
            fetching: VecDeque::new(),
            asked: None,
            current: None,
            next: None,
            said: 0,
            system_queue: Vec::new(),
            system_words: 0,
            system_speaking: false,
            first_bytes: None,
            first_sound: None,
        }
    }

    /// Queue `text`'s sentences: for the Gateway, or for the system voice once it took over.
    fn add(&mut self, text: &str) {
        let pieces = pieces(text);
        if self.fallen {
            self.system_queue.extend(pieces);
        } else {
            self.queue.extend(pieces);
        }
    }

    /// Start fetching sentences, in order, up to [`AHEAD`] at once.
    fn fetch_ahead(&mut self, say: &Say) {
        while self.fetching.len() < AHEAD {
            let Some(text) = self.queue.pop_front() else {
                return;
            };
            let ask = SpeechAsk {
                previous: self.asked.replace(text.clone()),
                next: self.queue.front().cloned(),
                text: text.clone(),
            };
            self.fetching.push_back((text, say(ask)));
        }
    }

    /// Load the first fetched sentence once it came, unless one already waits. A refusal hands the rest to the system
    /// voice.
    fn take_loaded(&mut self, load: &Load) {
        if self.next.is_some() {
            return;
        }
        let Some((_, fetching)) = self.fetching.front_mut() else {
            return;
        };
        let Some(answer) = fetching.poll() else {
            return;
        };
        let Some((text, _)) = self.fetching.pop_front() else {
            return;
        };
        self.first_bytes.get_or_insert_with(Instant::now);
        let loaded = answer.and_then(|speech| {
            let sound = load(speech.audio).ok_or(Refusal::Failed)?;
            Ok(Playing::new(sound, text.clone(), &speech.words))
        });
        match loaded {
            Ok(playing) => self.next = Some(playing),
            Err(refusal) => self.fall_back(text, refusal),
        }
    }

    /// The Gateway refused `text`: the system voice says it and the rest of the answer, after what is loaded.
    fn fall_back(&mut self, text: String, refusal: Refusal) {
        eprintln!(
            "nexus-desktop-gpui: voice: the Gateway's voice refused ({refusal:?}); the system voice says the rest"
        );
        if refusal.for_the_call() {
            self.system_only = true;
        }
        self.fallen = true;
        // `text` comes before anything the system voice already waits to say.
        self.system_queue.insert(0, text);
        // Dropping the fetches cancels them.
        self.system_queue.extend(self.fetching.drain(..).map(|(text, _)| text));
        self.system_queue.extend(self.queue.drain(..));
    }

    /// Start `next` `after` seconds from now, as the current sentence.
    fn start_next(&mut self, after: f64) {
        let Some(mut next) = self.next.take() else {
            return;
        };
        if !next.sound.start(after) {
            return self.fall_back(next.text, Refusal::Failed);
        }
        self.first_sound.get_or_insert_with(Instant::now);
        if let Some(done) = self.current.replace(next) {
            self.said += done.words;
        }
    }

    /// Move the sentences on. Whether the voice still speaks.
    fn advance(&mut self, say: &Say, load: &Load) -> bool {
        if !self.active {
            return false;
        }
        if let Some(current) = &self.current
            && !current.sound.playing()
        {
            self.said += current.words;
            self.current = None;
        }
        if !self.fallen {
            self.take_loaded(load);
            self.fetch_ahead(say);
        }
        // The next sentence starts as the one playing ends: scheduled on the audio clock, with no gap.
        if self.next.is_some() {
            match self.current.as_ref().map(Playing::left) {
                Some(left) if left <= LEAD => self.start_next(left),
                None => self.start_next(0.),
                Some(_) => {}
            }
        }
        if self.current.is_some() || self.next.is_some() {
            return true;
        }
        if self.fallen {
            if self.system_speaking && self.system.speaking() {
                return true;
            }
            if self.system_speaking {
                self.system_speaking = false;
                self.said += std::mem::take(&mut self.system_words);
            }
            if !self.system_queue.is_empty() {
                let text = std::mem::take(&mut self.system_queue).join(" ");
                self.system_words = reveal::word_count(&text);
                self.system_speaking = self.system.speak(&text);
                if self.system_speaking {
                    self.first_sound.get_or_insert_with(Instant::now);
                    return true;
                }
                // It cannot speak either: those words are dropped as said.
                self.said += std::mem::take(&mut self.system_words);
            }
        } else if !self.fetching.is_empty() || !self.queue.is_empty() {
            return true;
        }
        if self.open {
            return true;
        }
        self.active = false;
        false
    }

    fn progress(&mut self) -> Progress {
        let mut words = Some(self.said);
        let mut loudness = None;
        if let Some(current) = self.current.as_mut() {
            words = Some(self.said + current.begun().min(current.words));
            loudness = current.sound.loudness();
        } else if self.system_speaking {
            words = self
                .system
                .progress()
                .words
                .map(|said| self.said + said.min(self.system_words));
        }
        Progress {
            words,
            loudness,
            first_bytes: self.first_bytes,
            first_sound: self.first_sound,
        }
    }

    fn stop(&mut self) {
        if let Some(mut sound) = self.current.take() {
            sound.sound.stop();
        }
        if let Some(mut sound) = self.next.take() {
            sound.sound.stop();
        }
        // Dropping the fetches cancels them.
        self.fetching.clear();
        self.queue.clear();
        self.system_queue.clear();
        self.system.stop();
        self.system_speaking = false;
        self.active = false;
        self.open = false;
    }
}

impl GatewayVoice {
    pub fn new(say: Say, load: Load, system: Box<dyn Speaker>) -> GatewayVoice {
        GatewayVoice {
            say,
            load,
            run: RefCell::new(Run::new(system)),
        }
    }
}

impl Speaker for GatewayVoice {
    fn speak(&mut self, text: &str) -> bool {
        self.stop();
        let Self { say, load, run } = self;
        let run = run.get_mut();
        *run = Run {
            system_only: run.system_only,
            ..Run::new(std::mem::replace(&mut run.system, Box::new(Silent)))
        };
        run.fallen = run.system_only;
        run.active = true;
        run.open = true;
        run.add(text);
        if run.queue.is_empty() && run.system_queue.is_empty() {
            run.active = false;
            return false;
        }
        run.advance(say, load)
    }

    fn more(&mut self, text: &str) {
        let Self { say, load, run } = self;
        let run = run.get_mut();
        if !run.active {
            return;
        }
        run.add(text);
        run.advance(say, load);
    }

    fn close(&mut self) {
        self.run.get_mut().open = false;
    }

    fn stop(&mut self) {
        self.run.get_mut().stop();
    }

    fn speaking(&self) -> bool {
        self.run.borrow_mut().advance(&self.say, &self.load)
    }

    fn progress(&self) -> Progress {
        self.run.borrow_mut().progress()
    }
}

/// A voice that says nothing: the system voice's place while a new run takes it over.
struct Silent;

impl Speaker for Silent {
    fn speak(&mut self, _: &str) -> bool {
        false
    }
    fn stop(&mut self) {}
    fn speaking(&self) -> bool {
        false
    }
}

/// MP3 playback with AVFAudio's `AVAudioPlayer`, called by name through `objc2`: the typed binding would add a crate
/// for a few messages. A Mac without the class plays nothing, and the system voice speaks instead.
#[cfg(target_os = "macos")]
mod player {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_foundation::NSData;

    use super::{Sound, meter};

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {}

    struct Player {
        player: Retained<AnyObject>,
        /// When it was asked to start; `isPlaying` may say no until then.
        due: Cell<Option<Instant>>,
        stopped: bool,
    }

    impl Sound for Player {
        fn start(&mut self, after: f64) -> bool {
            let started: bool = if after > 0.001 {
                // SAFETY: `deviceCurrentTime` answers an NSTimeInterval; `playAtTime:` takes one and answers a BOOL.
                unsafe {
                    let now: f64 = msg_send![&*self.player, deviceCurrentTime];
                    msg_send![&*self.player, playAtTime: now + after]
                }
            } else {
                // SAFETY: `play` takes nothing and answers a BOOL.
                unsafe { msg_send![&*self.player, play] }
            };
            if started {
                self.due
                    .set(Some(Instant::now() + Duration::from_secs_f64(after.max(0.))));
            }
            started
        }

        fn playing(&self) -> bool {
            if self.stopped {
                return false;
            }
            // SAFETY: `isPlaying` takes nothing and answers a BOOL.
            let playing: bool = unsafe { msg_send![&*self.player, isPlaying] };
            // A sound scheduled to start soon plays.
            playing
                || self
                    .due
                    .get()
                    .is_some_and(|due| Instant::now() < due + Duration::from_millis(100))
        }

        fn stop(&mut self) {
            self.stopped = true;
            // SAFETY: `stop` takes nothing and answers nothing.
            unsafe { msg_send![&*self.player, stop] }
        }

        fn duration(&self) -> f64 {
            // SAFETY: `duration` takes nothing and answers an NSTimeInterval.
            unsafe { msg_send![&*self.player, duration] }
        }

        fn position(&self) -> f64 {
            // SAFETY: `currentTime` takes nothing and answers an NSTimeInterval.
            unsafe { msg_send![&*self.player, currentTime] }
        }

        fn loudness(&self) -> Option<f32> {
            // SAFETY: `updateMeters` takes nothing; `averagePowerForChannel:` takes an NSUInteger and answers a float.
            let db: f32 = unsafe {
                let _: () = msg_send![&*self.player, updateMeters];
                msg_send![&*self.player, averagePowerForChannel: 0usize]
            };
            Some(meter(db))
        }
    }

    pub fn load(bytes: Vec<u8>) -> Option<Box<dyn Sound>> {
        let class = AnyClass::get(c"AVAudioPlayer")?;
        let data = NSData::from_vec(bytes);
        // SAFETY: `+alloc` then `-initWithData:error:` (an `NSData`, and a nil error pointer) as AVAudioPlayer declares
        // them; it answers nil for audio it cannot read.
        let player: Option<Retained<AnyObject>> = unsafe {
            let allocated: objc2::rc::Allocated<AnyObject> = msg_send![class, alloc];
            msg_send![allocated, initWithData: &*data, error: std::ptr::null_mut::<*mut AnyObject>()]
        };
        let player = player?;
        // SAFETY: `setMeteringEnabled:` takes a BOOL; `prepareToPlay` takes nothing and answers a BOOL. Prepared, it
        // starts without the decoder's delay.
        let prepared: bool = unsafe {
            let _: () = msg_send![&*player, setMeteringEnabled: Bool::YES];
            msg_send![&*player, prepareToPlay]
        };
        prepared.then(|| {
            Box::new(Player {
                player,
                due: Cell::new(None),
                stopped: false,
            }) as Box<dyn Sound>
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod player {
    use super::Sound;

    pub fn load(_: Vec<u8>) -> Option<Box<dyn Sound>> {
        None
    }
}

#[cfg(test)]
#[path = "gateway_voice_tests.rs"]
mod tests;
