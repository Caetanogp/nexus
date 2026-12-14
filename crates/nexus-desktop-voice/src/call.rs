//! The hands-free call, without GPUI: the web kit's `createVoiceCall`, rule for rule. The microphone stays
//! open; each turn the person speaks is asked as a normal message in the conversation, and Nexus says the answer. The
//! person can talk over Nexus, mute the microphone, type, or end the call.
//!
//! An answer is said as it streams: its first sentence as soon as it is written ([`Call::streamed`]), the next ones
//! after it, and the rest once the agent is done ([`Call::answered`]). The caption and the echo filter keep only the
//! words the voice has begun ([`Call::progress`]).
//!
//! A relayed turn (a Code session's, a chat's, the side chat's) streams the same way, from its place's own agent: its
//! sentences go to the voice as its prose comes ([`Call::streamed`]). While the agent works without writing, the voice
//! ends what it said and the call thinks ([`Call::paused`]); the next prose starts the voice again. A card the agent
//! waits on is said once ([`Call::waits`]), and the turn's end says its last line ([`Call::relay_ended`]).
//!
//! The web's engine calls its ears, voice and timers itself. This one says what to do as [`Command`]s, and the pane
//! (`pane.rs`) does it and reports back: the ears opened or failed, a turn was heard, the agent answered, the voice
//! finished, a timer fired. Each answer, word and timer carries the turn or the timer it belongs to, so a late one
//! changes nothing, as the web's turn counter makes sure.

use nexus_desktop_core::agent::Message;

use nexus_desktop_services::dictation::Problem;

use super::reveal::{current_word, said_through, word_count};
use super::spoken::{continuation, is_echo, repeats, spoken_extras};

/// The call's eight states, and the two that end or weaken it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VoiceState {
    Ready,
    Listening,
    Thinking,
    Speaking,
    Interrupted,
    NeedsYou,
    CantHear,
    Muted,
    PoorConnection,
    Ended,
}

impl VoiceState {
    /// The one word under the mark.
    pub fn word(self) -> &'static str {
        match self {
            VoiceState::Ready => "Ready",
            VoiceState::Listening => "Listening",
            VoiceState::Thinking => "Thinking",
            VoiceState::Speaking => "Speaking",
            VoiceState::Interrupted => "Interrupted",
            VoiceState::NeedsYou => "Needs you",
            VoiceState::CantHear => "Can't hear you",
            VoiceState::Muted => "Muted",
            VoiceState::PoorConnection => "Poor connection",
            VoiceState::Ended => "Ended",
        }
    }
}

/// Interrupted, the mark settles for 600 ms, then it listens.
pub const YIELD_MS: u64 = 600;
/// The level each spoken word pulses to.
pub const WORD_LEVEL: f32 = 0.75;
/// A level under this is digital silence: a microphone that is off or muted, not a quiet room.
pub const SILENCE_FLOOR: f32 = 0.002;
/// Digital silence this long while listening reads as can't hear you.
pub const CANT_HEAR_MS: i64 = 6_000;
/// After a lost connection, it tries again this often while the call lasts.
pub const RETRY_MS: u64 = 5_000;
/// The microphone has no echo cancellation, so it hears the answer from the speakers. The speech service ends a turn
/// on silence: the turn holding the end of the answer arrives up to a second or two after the voice stops. For this
/// long after the voice stops, what repeats the answer is dropped.
pub const ECHO_TAIL_MS: i64 = 2_500;
/// The turn the ears had open while Nexus spoke keeps the answer as its echo until it ends, but never longer than this
/// after the voice stops: a turn that never ends does not keep filtering the person's words.
pub const ECHO_TURN_MS: i64 = 8_000;

/// The pane adds its offer, "Switch to text?".
pub const POOR_CONNECTION: &str = "Connection is weak.";
pub const SILENT: &str = "I can't hear you. Check your microphone, or click Type.";
pub const UNANSWERED_TEXT: &str = "Nexus did not answer. Say it again, or click Type.";
/// The system refused the microphone: the pane adds "Open System Settings ›" and "Type instead".
pub const DENIED: &str = "Nexus can't use the microphone.";

/// Why the ears cannot hear: the line under the captions.
fn deaf(problem: Problem) -> &'static str {
    match problem {
        Problem::Denied => DENIED,
        Problem::NoMicrophone => "No microphone found. Click Type to go on.",
        Problem::Unavailable | Problem::Failed => "Voice isn't available here. Click Type.",
    }
}

/// What the agent's reply gives the call: the words to say and the reply's messages, or why there are none.
#[derive(Clone, Debug, PartialEq)]
pub enum VoiceReply {
    Said {
        say: String,
        needs_you: bool,
        messages: Vec<Message>,
    },
    Problem {
        text: String,
        offline: bool,
    },
}

impl VoiceReply {
    pub fn unanswered() -> VoiceReply {
        VoiceReply::Problem {
            text: UNANSWERED_TEXT.into(),
            offline: false,
        }
    }
}

/// What the call asks the pane to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Open the microphone and the speech service; report back with `opening`.
    Open { opening: u64 },
    /// Close the microphone and the connection. An open still running ends without opening.
    Close,
    /// Ask the words as a normal turn of the conversation; answer with `turn`.
    Ask { turn: u64, words: String },
    /// Start saying the text; its words and its end come back with `turn`. More may follow until `Finish`.
    Speak { turn: u64, text: String },
    /// Say these sentences after what `turn`'s voice says now.
    More { turn: u64, text: String },
    /// Nothing more comes for `turn`'s voice: it ends once said.
    Finish { turn: u64 },
    /// Stop the voice at once.
    Hush,
    /// Fire `timer` after `ms`.
    Later { timer: Timer, ms: u64 },
}

/// A timer the call set. A newer one of the same kind, or the end of the call, makes an older one fire for nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    Yield(u64),
    Retry(u64),
}

pub use nexus_desktop_models::voice_summary::{VoiceTurn, Who};

/// The call once it ends: what was said, and every message of the agent's replies, for the thread.
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceRecord {
    pub started_at: i64,
    pub ended_at: i64,
    pub turns: Vec<VoiceTurn>,
    pub messages: Vec<Message>,
}

/// The answer the voice says or just said, as the microphone may hear it back: its words are the part of
/// [`Call::said`] the voice has begun ([`Call::spoken_part`]).
#[derive(Debug, Default)]
struct Echo {
    /// When the voice stopped; `None` while it speaks.
    quiet_at: Option<i64>,
    /// The ears heard words of a turn while the answer could be heard, and that turn has not ended.
    turn_open: bool,
}

impl Echo {
    /// Whether words heard at `now`, with the voice stopped, may still be the answer coming back.
    fn lingers(&self, now: i64) -> bool {
        let Some(quiet_at) = self.quiet_at else {
            return false;
        };
        let since = now - quiet_at;
        since < ECHO_TAIL_MS || (self.turn_open && since < ECHO_TURN_MS)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trouble {
    Lost,
    Deaf,
    Silent,
}

/// The call. Times are epoch ms, from the caller's clock.
#[derive(Debug)]
pub struct Call {
    state: VoiceState,
    muted: bool,
    needs_you: bool,
    ended: bool,
    ears_open: bool,
    trouble: Option<Trouble>,
    // Each answer and each end moves `turn` on, so a late answer, word or end of an older turn changes nothing. Each
    // opening or closing of the ears moves `opening` on.
    turn: u64,
    opening: u64,
    echo: Option<Echo>,
    pending: Option<String>,
    /// The turns whose asks are in flight. A turn the person talked over while it streamed is still waited for, and
    /// so is every one once the call ended: their answers land in the thread, unspoken.
    asking: Vec<u64>,
    /// This turn's answer is said as it streams, and its end has not come.
    streaming: bool,
    /// This turn's answer has been given to the voice.
    voiced: bool,
    /// The turns are relayed to a place's own agent, which streams their answers in pieces and ends them.
    relay: bool,
    /// A relayed turn's prose paused: the agent works on something else.
    paused: bool,
    /// What a relayed turn says once the voice ends the utterance it closed: prose that came meanwhile, its end.
    after: Vec<String>,
    /// The words of `said` before the voice's utterance now: its progress counts from there.
    base: usize,
    last_sound: i64,
    timers: u64,
    yield_timer: Option<(u64, u64)>,
    retry_timer: Option<u64>,
    started_at: i64,
    ended_at: Option<i64>,
    turns: Vec<VoiceTurn>,
    messages: Vec<Message>,
    commands: Vec<Command>,
    /// The person's words: live while they talk, then the last thing they said.
    pub heard: String,
    /// What Nexus says or said last: all of it given to the voice.
    pub said: String,
    /// The words of `said` the voice has begun; `None` when the voice cannot tell, and all of it shows.
    shown: Option<usize>,
    pub problem: Option<String>,
    /// The voice's level, 0 to 1: the microphone's while listening, a pulse per word while speaking.
    pub level: f32,
    /// The level the call set last, until the pane takes it: the mark's own pulse fades between them.
    level_event: Option<f32>,
}

impl Call {
    pub fn new(now: i64) -> Call {
        Call {
            state: VoiceState::Ready,
            muted: false,
            needs_you: false,
            ended: false,
            ears_open: false,
            trouble: None,
            turn: 0,
            opening: 0,
            echo: None,
            pending: None,
            asking: Vec::new(),
            streaming: false,
            voiced: false,
            relay: false,
            paused: false,
            after: Vec::new(),
            base: 0,
            last_sound: now,
            timers: 0,
            yield_timer: None,
            retry_timer: None,
            started_at: now,
            ended_at: None,
            turns: Vec::new(),
            messages: Vec::new(),
            commands: Vec::new(),
            heard: String::new(),
            said: String::new(),
            shown: None,
            problem: None,
            level: 0.,
            level_event: None,
        }
    }

    /// A call whose turns go to a place's own agent ([`Command::Ask`] relays them), and whose answers stream back in
    /// pieces: [`Call::streamed`], [`Call::paused`], [`Call::waits`], then [`Call::relay_ended`].
    pub fn relayed(now: i64) -> Call {
        Call {
            relay: true,
            ..Call::new(now)
        }
    }

    pub fn state(&self) -> VoiceState {
        self.state
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    pub fn ended(&self) -> bool {
        self.ended
    }

    /// The level the call set since the last look, if it set one.
    pub fn take_level(&mut self) -> Option<f32> {
        self.level_event.take()
    }

    fn emit_level(&mut self, value: f32) {
        self.level = value;
        self.level_event = Some(value);
    }

    /// What to do now, in order.
    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }

    fn set(&mut self, next: VoiceState) {
        if next == self.state {
            return;
        }
        self.state = next;
        if next != VoiceState::Listening && next != VoiceState::Speaking {
            self.emit_level(0.);
        }
    }

    /// Where the call rests between turns.
    fn rest(&self) -> VoiceState {
        if self.muted {
            return VoiceState::Muted;
        }
        match self.trouble {
            Some(Trouble::Lost) => VoiceState::PoorConnection,
            Some(_) => VoiceState::CantHear,
            None if !self.ears_open => VoiceState::Ready,
            None if self.needs_you => VoiceState::NeedsYou,
            None => VoiceState::Listening,
        }
    }

    /// Rests, unless a turn is under way: thinking, speaking and the yield settle by themselves.
    fn settle(&mut self) {
        if !matches!(
            self.state,
            VoiceState::Thinking | VoiceState::Speaking | VoiceState::Interrupted
        ) {
            self.set(self.rest());
        }
    }

    fn timer(&mut self) -> u64 {
        self.timers += 1;
        self.timers
    }

    fn schedule_retry(&mut self) {
        let id = self.timer();
        self.retry_timer = Some(id);
        self.commands.push(Command::Later {
            timer: Timer::Retry(id),
            ms: RETRY_MS,
        });
    }

    fn close_ears(&mut self) {
        self.opening += 1;
        self.ears_open = false;
        self.commands.push(Command::Close);
    }

    fn lose(&mut self) {
        self.close_ears();
        self.trouble = Some(Trouble::Lost);
        self.problem = Some(POOR_CONNECTION.into());
        self.settle();
        self.schedule_retry();
    }

    fn listen(&mut self) {
        self.opening += 1;
        self.commands.push(Command::Open { opening: self.opening });
    }

    /// Opens the microphone (its permission is asked then, and only then) and listens.
    pub fn start(&mut self) {
        if !self.ended {
            self.listen();
        }
    }

    /// The ears of `opening` hear.
    pub fn ears_opened(&mut self, opening: u64, now: i64) {
        if opening != self.opening || self.ended {
            return;
        }
        self.ears_open = true;
        self.trouble = None;
        self.last_sound = now;
        self.problem = None;
        self.settle();
    }

    /// The ears of `opening` could not open: a refused or missing microphone, no speech service, or no connection.
    pub fn ears_failed(&mut self, opening: u64, problem: Problem) {
        if opening != self.opening || self.ended {
            return;
        }
        self.ears_open = false;
        if problem == Problem::Failed {
            return self.lose();
        }
        self.trouble = Some(Trouble::Deaf);
        self.problem = Some(deaf(problem).into());
        self.settle();
    }

    /// Tries the connection or the microphone again.
    pub fn retry(&mut self) {
        if self.ended || self.muted {
            return;
        }
        if self.ears_open {
            self.trouble = None;
            self.problem = None;
            self.settle();
            return;
        }
        self.listen();
    }

    fn answer(&mut self, said: String, now: i64) {
        self.turn += 1;
        self.echo = None;
        self.needs_you = false;
        self.turns.push(VoiceTurn {
            who: Who::You,
            text: said.clone(),
            at: now,
        });
        self.heard = said.clone();
        self.said.clear();
        self.shown = None;
        self.streaming = false;
        self.voiced = false;
        self.paused = false;
        self.after.clear();
        self.base = 0;
        self.problem = None;
        self.set(VoiceState::Thinking);
        self.asking.push(self.turn);
        self.commands.push(Command::Ask {
            turn: self.turn,
            words: said,
        });
    }

    fn keep(&mut self, say: &str, messages: Vec<Message>, now: i64) {
        self.messages.extend(messages);
        if !say.is_empty() {
            self.turns.push(VoiceTurn {
                who: Who::Nexus,
                text: say.to_string(),
                at: now,
            });
        }
    }

    /// A sentence of `turn`'s answer, whole, while the answer still streams: the first one starts the voice, the next
    /// ones follow it. In a relayed turn, prose after a pause starts the voice again.
    pub fn streamed(&mut self, turn: u64, sentence: &str) {
        let sentence = sentence.trim();
        if self.ended || turn != self.turn || sentence.is_empty() {
            return;
        }
        if self.relay {
            self.paused = false;
            if self.voiced && !self.streaming {
                match self.state {
                    // The voice still says what it closed: this follows once it ends.
                    VoiceState::Speaking => self.after.push(sentence.to_string()),
                    VoiceState::Thinking | VoiceState::NeedsYou if self.asking.contains(&turn) => {
                        self.needs_you = false;
                        self.utter(turn, sentence);
                    }
                    _ => {}
                }
                return;
            }
        }
        match self.state {
            VoiceState::Thinking if !self.voiced => {
                self.said = sentence.to_string();
                self.shown = None;
                self.streaming = true;
                self.voiced = true;
                self.echo = Some(Echo::default());
                self.set(VoiceState::Speaking);
                self.commands.push(Command::Speak {
                    turn,
                    text: sentence.to_string(),
                });
            }
            VoiceState::Speaking if self.streaming => {
                self.said.push(' ');
                self.said.push_str(sentence);
                self.commands.push(Command::More {
                    turn,
                    text: sentence.to_string(),
                });
            }
            _ => {}
        }
    }

    /// Start a new utterance of `turn`'s answer with `text`, after what the voice already said of it.
    fn utter(&mut self, turn: u64, text: &str) {
        if self.said.is_empty() {
            self.base = 0;
            self.said = text.to_string();
            self.shown = None;
        } else {
            self.base = word_count(&self.said);
            self.said.push(' ');
            self.said.push_str(text);
            if self.shown.is_some() {
                self.shown = Some(self.base);
            }
        }
        self.streaming = true;
        self.voiced = true;
        self.echo = Some(Echo::default());
        self.set(VoiceState::Speaking);
        self.commands.push(Command::Speak {
            turn,
            text: text.to_string(),
        });
    }

    /// Close the utterance under way: the voice ends once it said it.
    fn close_utterance(&mut self, turn: u64) {
        self.streaming = false;
        self.commands.push(Command::Finish { turn });
    }

    /// A relayed turn's prose paused: the agent works on something else (a tool, a sub-agent). The voice ends what it
    /// says, and the call thinks until the next prose or the end.
    pub fn paused(&mut self, turn: u64) {
        if !self.relay || self.ended || turn != self.turn {
            return;
        }
        self.paused = true;
        if self.state == VoiceState::Speaking && self.streaming {
            self.close_utterance(turn);
        }
    }

    /// A relayed turn waits on a card in its place (an approval, a question): `line` says so, once. The call never
    /// answers it; once said, it rests on Needs you, and the person may speak.
    pub fn waits(&mut self, turn: u64, line: &str) {
        let line = line.trim();
        if !self.relay || self.ended || turn != self.turn || line.is_empty() {
            return;
        }
        self.needs_you = true;
        match self.state {
            VoiceState::Speaking if self.streaming => {
                self.said.push(' ');
                self.said.push_str(line);
                self.commands.push(Command::More {
                    turn,
                    text: line.to_string(),
                });
                self.close_utterance(turn);
            }
            VoiceState::Speaking => self.after.push(line.to_string()),
            _ => {
                self.utter(turn, line);
                self.close_utterance(turn);
            }
        }
    }

    /// A relayed turn ended in its place: `reply` says its last line, after what the voice said of it, or why it
    /// ended. A stale turn (talked over, or the call ended) only stops being waited for.
    pub fn relay_ended(&mut self, turn: u64, reply: VoiceReply, now: i64) {
        self.asking.retain(|asked| *asked != turn);
        if self.ended || turn != self.turn {
            if self.ended && self.asking.is_empty() && self.ended_at.is_none() {
                self.ended_at = Some(now);
            }
            return;
        }
        self.paused = false;
        let tail = match reply {
            VoiceReply::Problem { text, offline } => {
                if offline {
                    self.trouble = Some(Trouble::Lost);
                    self.schedule_retry();
                }
                self.problem = Some(if offline { POOR_CONNECTION.into() } else { text });
                String::new()
            }
            VoiceReply::Said { say, needs_you, .. } => {
                self.needs_you = needs_you;
                say.trim().to_string()
            }
        };
        let mut whole = self.said.clone();
        for line in self.after.iter().chain(Some(&tail).filter(|tail| !tail.is_empty())) {
            if !whole.is_empty() {
                whole.push(' ');
            }
            whole.push_str(line);
        }
        self.keep(&whole, Vec::new(), now);
        match self.state {
            VoiceState::Speaking if self.streaming => {
                if !tail.is_empty() {
                    self.said.push(' ');
                    self.said.push_str(&tail);
                    self.commands.push(Command::More { turn, text: tail });
                }
                self.close_utterance(turn);
            }
            // The voice ends what it closed, then says the rest ([`Call::spoken`]).
            VoiceState::Speaking => {
                if !tail.is_empty() {
                    self.after.push(tail);
                }
            }
            _ if tail.is_empty() => self.set(self.rest()),
            _ => {
                self.utter(turn, &tail);
                self.close_utterance(turn);
            }
        }
    }

    /// The agent answered `turn`'s ask.
    pub fn answered(&mut self, turn: u64, reply: VoiceReply, now: i64) {
        let waited = self.asking.contains(&turn);
        self.asking.retain(|asked| *asked != turn);
        if self.ended || turn != self.turn {
            // Ended, or talked over while it streamed: the answer lands in the thread, unspoken.
            if waited && let VoiceReply::Said { say, messages, .. } = reply {
                self.keep(&say, messages, now);
            }
            if self.ended && self.asking.is_empty() && self.ended_at.is_none() {
                self.ended_at = Some(now);
            }
            return;
        }
        match reply {
            VoiceReply::Problem { text, offline } => {
                if offline {
                    self.trouble = Some(Trouble::Lost);
                    self.schedule_retry();
                }
                self.problem = Some(if offline { POOR_CONNECTION.into() } else { text });
                if self.streaming {
                    // What was said stays said; the voice ends after it.
                    self.streaming = false;
                    self.commands.push(Command::Finish { turn });
                    return;
                }
                self.set(self.rest());
            }
            VoiceReply::Said {
                say,
                needs_you,
                messages,
            } => {
                let extras = spoken_extras(&messages);
                self.keep(&say, messages, now);
                self.needs_you = needs_you;
                if self.streaming {
                    // The rest of the answer follows what was said; an answer the agent rewrote keeps what the voice
                    // already said, and adds only what waits for the person.
                    self.streaming = false;
                    let rest = continuation(&self.said, &say).unwrap_or(extras);
                    if !rest.is_empty() {
                        self.said.push(' ');
                        self.said.push_str(&rest);
                        self.commands.push(Command::More { turn, text: rest });
                    }
                    self.commands.push(Command::Finish { turn });
                    return;
                }
                if self.voiced {
                    // Its voice already ended: the answer only lands.
                    return self.settle();
                }
                self.said = say.clone();
                self.shown = None;
                if say.is_empty() {
                    return self.set(self.rest());
                }
                self.voiced = true;
                self.echo = Some(Echo::default());
                self.set(VoiceState::Speaking);
                self.commands.push(Command::Speak { turn, text: say });
                self.commands.push(Command::Finish { turn });
            }
        }
    }

    /// Whether `turn`'s answer is still waited for.
    pub fn waits_for(&self, turn: u64) -> bool {
        self.asking.contains(&turn)
    }

    /// The voice has begun `words` words of `turn`'s answer: the caption and the echo filter keep those.
    pub fn progress(&mut self, turn: u64, words: usize) {
        let words = self.base + words;
        if turn == self.turn && self.state == VoiceState::Speaking && self.shown != Some(words) {
            self.shown = Some(words);
        }
    }

    /// The part of `said` the voice has begun.
    fn spoken_part(&self) -> &str {
        match self.shown {
            Some(words) => said_through(&self.said, words),
            None => &self.said,
        }
    }

    /// The caption of what Nexus says: the words begun, and the byte range of the one being said, if it is still
    /// speaking. The words not yet said do not show.
    pub fn caption(&self) -> (&str, Option<std::ops::Range<usize>>) {
        let shown = self.spoken_part();
        let current = match self.shown {
            Some(words) if self.state == VoiceState::Speaking && words > 0 => Some(current_word(&self.said, words)),
            _ => None,
        };
        (shown, current)
    }

    /// The voice said a word of `turn`'s answer.
    pub fn word(&mut self, turn: u64) {
        if turn == self.turn && self.state == VoiceState::Speaking {
            self.emit_level(WORD_LEVEL);
        }
    }

    /// The voice finished `turn`'s answer, or stopped, or failed, at `now`. The answer stays the echo a while
    /// ([`ECHO_TAIL_MS`]).
    pub fn spoken(&mut self, turn: u64, now: i64) {
        if turn != self.turn || self.state != VoiceState::Speaking {
            return;
        }
        // The voice said it all.
        self.streaming = false;
        if self.shown.is_some() {
            self.shown = Some(word_count(&self.said));
        }
        if let Some(echo) = &mut self.echo {
            echo.quiet_at = Some(now);
        }
        if self.relay {
            let open = self.asking.contains(&turn);
            if !self.after.is_empty() {
                // What came while the voice ended its utterance: said now, and closed unless prose still comes.
                let next = std::mem::take(&mut self.after).join(" ");
                self.utter(turn, &next);
                if !open || self.paused || self.needs_you {
                    self.close_utterance(turn);
                }
                return;
            }
            if open && !self.needs_you {
                // The agent still works on the turn.
                return self.set(VoiceState::Thinking);
            }
        }
        self.set(self.rest());
    }

    /// What Nexus is saying, while it speaks.
    fn saying(&self) -> &str {
        match &self.echo {
            Some(_) if self.state == VoiceState::Speaking => self.spoken_part(),
            _ => "",
        }
    }

    /// Whether words heard with the voice stopped are the end of its answer coming back through the microphone.
    fn lingering_echo(&self, words: &str, now: i64) -> bool {
        self.echo
            .as_ref()
            .is_some_and(|echo| echo.lingers(now) && repeats(words, self.spoken_part()))
    }

    /// A relayed turn still under way, cut short: its record keeps what the voice said of it.
    fn keep_said(&mut self) {
        if self.relay && self.voiced && self.asking.contains(&self.turn) {
            let said = self.spoken_part().to_string();
            let at = self.turns.last().map_or(self.started_at, |turn| turn.at);
            self.keep(&said, Vec::new(), at);
        }
    }

    /// Talks over Nexus: it stops at once, settles for 600 ms, and listens.
    pub fn interrupt(&mut self) {
        if self.ended || self.state != VoiceState::Speaking {
            return;
        }
        self.keep_said();
        self.turn += 1;
        self.commands.push(Command::Hush);
        // The queued sentences are dropped; the caption keeps the words said.
        self.streaming = false;
        self.after.clear();
        // The person talks: what they say is theirs, even when it repeats the answer.
        self.echo = None;
        self.set(VoiceState::Interrupted);
        let id = self.timer();
        self.yield_timer = Some((id, self.turn));
        self.commands.push(Command::Later {
            timer: Timer::Yield(id),
            ms: YIELD_MS,
        });
    }

    /// A timer the call set fired.
    pub fn fired(&mut self, timer: Timer, now: i64) {
        match timer {
            Timer::Yield(id) => {
                let Some((current, mine)) = self.yield_timer else {
                    return;
                };
                if current != id {
                    return;
                }
                self.yield_timer = None;
                if mine != self.turn || self.ended {
                    return;
                }
                match self.pending.take() {
                    Some(next) => self.answer(next, now),
                    None => self.set(self.rest()),
                }
            }
            Timer::Retry(id) => {
                if self.retry_timer != Some(id) {
                    return;
                }
                self.retry_timer = None;
                if !self.ended && !self.muted && self.trouble == Some(Trouble::Lost) {
                    self.retry();
                }
            }
        }
    }

    /// A turn the person said or typed: asked now, or after the yield when Nexus is speaking.
    fn take(&mut self, said: &str, typed: bool, now: i64) {
        let words = said.trim();
        if words.is_empty() || self.ended {
            return;
        }
        if !typed {
            let echo = self.state != VoiceState::Speaking && self.lingering_echo(words, now);
            // The ears' turn ended: the next one starts after the answer.
            if let Some(open) = &mut self.echo {
                open.turn_open = false;
            }
            if echo {
                return;
            }
        }
        match self.state {
            VoiceState::Speaking => {
                if !typed && is_echo(words, self.saying()) {
                    return;
                }
                self.pending = Some(words.to_string());
                self.interrupt();
            }
            VoiceState::Interrupted => self.pending = Some(words.to_string()),
            VoiceState::Thinking => {}
            _ => self.answer(words.to_string(), now),
        }
    }

    /// Words the person typed in the call, asked as a turn.
    pub fn type_words(&mut self, words: &str, now: i64) {
        self.take(words, true, now);
    }

    /// The words of the turn being spoken, as they come. Words that are Nexus's own voice never show as the person's.
    pub fn heard_words(&mut self, live: &str, now: i64) {
        if self.ended || self.muted || live.trim().is_empty() {
            return;
        }
        let speaking = self.state == VoiceState::Speaking;
        if let Some(echo) = &mut self.echo
            && (speaking || echo.lingers(now))
        {
            echo.turn_open = true;
        }
        match self.state {
            VoiceState::Speaking => {
                if !is_echo(live, self.saying()) {
                    self.interrupt();
                }
            }
            VoiceState::Listening | VoiceState::NeedsYou | VoiceState::Interrupted => {
                if self.lingering_echo(live, now) {
                    return;
                }
                if self.state == VoiceState::NeedsYou {
                    self.set(VoiceState::Listening);
                }
                self.heard = live.to_string();
            }
            _ => {}
        }
    }

    /// A turn ended: what the person said, with punctuation.
    pub fn heard_turn(&mut self, said: &str, now: i64) {
        if !self.muted {
            self.take(said, false, now);
        }
    }

    /// The microphone's level, 0 to 1, about ten times a second.
    pub fn heard_level(&mut self, value: f32, now: i64) {
        if self.ended || self.muted {
            return;
        }
        if value > SILENCE_FLOOR {
            self.last_sound = now;
            if self.trouble == Some(Trouble::Silent) {
                self.trouble = None;
                self.problem = None;
                self.settle();
            }
        } else if self.trouble.is_none()
            && now - self.last_sound > CANT_HEAR_MS
            && matches!(self.state, VoiceState::Listening | VoiceState::NeedsYou)
        {
            self.trouble = Some(Trouble::Silent);
            self.problem = Some(SILENT.into());
            self.settle();
        }
        if self.state == VoiceState::Listening {
            self.emit_level(value);
        }
    }

    /// The connection to the speech service broke and did not come back.
    pub fn heard_lost(&mut self) {
        if !self.ended && !self.muted && self.ears_open {
            self.lose();
        }
    }

    /// Mutes or unmutes the microphone. Muted, Nexus still finishes what it is saying.
    pub fn toggle_mute(&mut self, now: i64) {
        if self.ended {
            return;
        }
        self.muted = !self.muted;
        if self.muted {
            self.close_ears();
            self.retry_timer = None;
            self.trouble = None;
            self.problem = None;
            self.settle();
            return;
        }
        self.last_sound = now;
        self.settle();
        self.listen();
    }

    /// Ends the call. An answer still coming is waited for, unspoken, so it lands in the thread ([`Call::record`]).
    pub fn end(&mut self, now: i64) {
        if self.ended {
            return;
        }
        self.keep_said();
        self.ended = true;
        self.turn += 1;
        self.yield_timer = None;
        self.retry_timer = None;
        self.close_ears();
        if self.state == VoiceState::Speaking {
            self.commands.push(Command::Hush);
        }
        self.streaming = false;
        self.after.clear();
        if self.asking.is_empty() {
            self.ended_at = Some(now);
        }
        self.set(VoiceState::Ended);
    }

    /// The call's record, once it ended and no answer is still coming.
    pub fn record(&self) -> Option<VoiceRecord> {
        Some(VoiceRecord {
            started_at: self.started_at,
            ended_at: self.ended_at?,
            turns: self.turns.clone(),
            messages: self.messages.clone(),
        })
    }
}

#[cfg(test)]
#[path = "call_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "call_relay_tests.rs"]
mod relay_tests;
