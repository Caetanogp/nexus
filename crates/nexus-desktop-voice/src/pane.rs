//! Voice mode's pane (Nexus UI's `voice-pane.tsx`): beside the thread, or over it in a narrow window.
//! The mark at 120 px with its voice ring, one word under it, then the last two turns as captions (You quiet, Nexus
//! larger), and Mute · Type · End at the foot: round buttons with their names under them, End the only filled one.
//! The mode pill at the top says voice is on and leaves it. Type opens a box under the captions.
//! The captions are live: the person's last two lines, and the newest six lines of what Nexus says. They fill the room
//! between the mark and the foot and are clipped there, so a long answer never moves the mark or covers the buttons.
//! The older lines fade out at the top of Nexus's caption instead of being cut through.
//! Esc or End leaves voice and keeps the conversation: the summary card and the writes the call asked for land in the
//! thread ([`VoiceEvent::Ended`]). While Nexus speaks, Space talks over it. The pane itself takes the focus when it
//! opens, not a button, so Space never presses End by accident.
//!
//! The pane runs the call (`call.rs`): it does each [`Command`] (the ears, the ask, the voice, the timers) and tells
//! the call what came of it. It redraws only when what it shows changed; the level goes to the mark, which draws
//! its own frames (`mark.rs`).
//!
//! The answer is said as it streams: each sentence goes to the voice as soon as it is whole. The Assistant's ask streams
//! it here; a relayed turn's place feeds its answer as it grows ([`VoicePane::relayed`]), through the same cut
//! (`stream.rs`), voice, caption and echo filter. While Nexus speaks, the
//! pane looks at the voice each frame: the caption shows the words it has begun, the one it says now marked, and the
//! ring follows its loudness. The caption's lines glide up as new ones come; the word under the mark fades in.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::agent::{self as rules, Message};

use super::ask::{AskReading, Read};
use super::call::{Call, Command, Timer, VoiceReply, VoiceState};
use super::ears::{Heard, Hearing};
use super::latency::Latency;
use super::mark::VoiceMark;
use super::speaker::Speaker;
use super::spoken::{VoiceSummary, summarize};
use super::stream::{Answer, AnswerStream};

/// How often the pane looks how far the voice got, and whether it still speaks: each frame, at 30 fps.
const SPEAKING_POLL: Duration = Duration::from_millis(33);
/// Without word events the level pulses this often, slower than 3 Hz (`browser-voice.ts`'s `PULSE_MS`).
const PULSE: Duration = Duration::from_millis(350);
/// A voice may report silence for a moment after it starts: an end sooner than this is not trusted.
const SPEECH_GRACE: Duration = Duration::from_millis(300);
/// The pane's width beside the thread.
pub const WIDTH: f32 = 400.;
/// The mark's room (its ring's) and the word under it: the centre never gets less, so nothing overlaps the mark.
const CENTER_MIN: f32 = super::mark::SIZE * super::motion::RING_ROOM + 4. + 26.;
/// Nexus's caption: its line height, and the lines it shows at most (the web's six), the newest at the bottom.
const SAID_LINE: f32 = 23.;
const SAID_LINES: f32 = 6.;
/// The person's caption shows two lines at most, then an ellipsis.
const HEARD_LINES: usize = 2;
/// The captions' room: the person's two lines and Nexus's six, with their labels. It is fixed, so the mark does not move
/// while Nexus speaks; in a short pane it shrinks, and the captions are clipped, never the mark or the foot.
const CAPTIONS_ROOM: f32 = 18. + 2. * 19.6 + 10. + 18. + SAID_LINES * SAID_LINE;
/// The foot's discs, and the room between them (`.voice-pane-disc`, `.voice-pane-foot`).
const DISC: f32 = 52.;
const FOOT_GAP: f32 = 36.;
/// The pane's column is no wider than the web's, centred, when the pane covers a wide thread.
const COLUMN_MAX: f32 = 560.;

/// The ears and the agent the call uses: the signed-in account's gateway in the app (`AccountGateway`, in
/// `workspace/gateway_access.rs`), fakes in the tests.
pub trait Senses {
    /// Open the microphone and the speech service.
    fn hear(&self) -> Hearing;
    /// One call to the agent API.
    fn ask(&self, call: nexus_desktop_models::agent::Call) -> nexus_desktop_models::agent::Stream;
}

/// Who answers the call's turns: the Assistant's conversation, asked here, or a place's own agent (a Code session's,
/// a chat's, the side chat's), which the view that opened the pane relays to ([`VoiceEvent::Relay`]). `place` is
/// what the voice calls it.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Assistant { conversation: Option<String> },
    Relay { place: &'static str },
}

/// What the pane tells the Assistant, or the Code session it relays to.
#[derive(Clone, Debug, PartialEq)]
pub enum VoiceEvent {
    /// The call asked in this conversation, or started it.
    Kept(String),
    /// A relayed call: send `words` to the place's agent as the person's message, feed its answer to `turn` with
    /// [`VoicePane::relayed`] as it streams, or end the turn with [`VoicePane::answered`] when it never went out.
    Relay { turn: u64, words: String },
    /// The call ended and nothing is still coming: its card, if anything was said, and the writes it asked for.
    Ended {
        summary: Option<VoiceSummary>,
        writes: Vec<Message>,
    },
    /// Switch to text: the call ends and the caret goes to the composer.
    SwitchToText,
}

/// What the pane shows, to tell whether it must redraw.
#[derive(Clone, PartialEq)]
struct Shown {
    state: VoiceState,
    heard: String,
    said: String,
    current: Option<std::ops::Range<usize>>,
    problem: Option<String>,
    muted: bool,
}

pub struct VoicePane {
    call: Call,
    senses: Rc<dyn Senses>,
    speaker: Box<dyn Speaker>,
    mark: Entity<VoiceMark>,
    level: Rc<Cell<f32>>,
    target: Target,
    focus: FocusHandle,
    typing: Option<Entity<InputState>>,
    /// Nexus's caption starts above its room, as the last frame laid it out: its top fades out.
    said_cut: Rc<Cell<bool>>,
    /// The executor's clock and the wall clock when the call started: the call's times are epoch ms.
    origin: (Instant, i64),
    landed: bool,
    /// The last ask's turn and its waits, for the debug log.
    latency: Option<(u64, Latency)>,
    /// The words the voice had begun at the last look.
    words: Option<usize>,
    /// The relayed turn whose answer streams, and its cut.
    relaying: Option<(u64, AnswerStream)>,
    _hearing: Option<Task<()>>,
    /// The asks in flight, by turn: one the person talked over still lands its answer in the thread.
    _asking: Vec<(u64, Task<()>)>,
    _speaking: Option<Task<()>>,
    _yield: Option<Task<()>>,
    _retry: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<VoiceEvent> for VoicePane {}

impl VoicePane {
    /// Open the pane and start the call in `conversation`. The microphone is asked for now, and only now.
    pub fn new(
        senses: Rc<dyn Senses>,
        speaker: Box<dyn Speaker>,
        conversation: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> VoicePane {
        Self::open(senses, speaker, Target::Assistant { conversation }, window, cx)
    }

    /// Open the pane for a place with its own agent, which the voice calls `place` ("session", "chat", "side chat"):
    /// each turn goes out as [`VoiceEvent::Relay`], not to the agent API.
    pub fn for_place(
        senses: Rc<dyn Senses>,
        speaker: Box<dyn Speaker>,
        place: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> VoicePane {
        Self::open(senses, speaker, Target::Relay { place }, window, cx)
    }

    fn open(
        senses: Rc<dyn Senses>,
        speaker: Box<dyn Speaker>,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> VoicePane {
        let level = Rc::new(Cell::new(0.));
        let mark = cx.new(|cx| VoiceMark::new(level.clone(), cx));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let wall = chrono::Utc::now().timestamp_millis();
        let call = match target {
            Target::Assistant { .. } => Call::new(wall),
            Target::Relay { .. } => Call::relayed(wall),
        };
        let mut pane = VoicePane {
            call,
            senses,
            speaker,
            mark,
            level,
            target,
            focus,
            typing: None,
            said_cut: Rc::new(Cell::new(false)),
            origin: (cx.background_executor().now(), wall),
            landed: false,
            latency: None,
            words: None,
            relaying: None,
            _hearing: None,
            _asking: Vec::new(),
            _speaking: None,
            _yield: None,
            _retry: None,
            _subscriptions: Vec::new(),
        };
        pane.act(cx, |call, _| call.start());
        pane
    }

    /// Epoch ms now, on the executor's clock so the tests can move it.
    fn now(&self, cx: &App) -> i64 {
        let (instant, wall) = self.origin;
        wall + cx
            .background_executor()
            .now()
            .saturating_duration_since(instant)
            .as_millis() as i64
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn state(&self) -> VoiceState {
        self.call.state()
    }

    /// Whether the focus is in the pane: on it, or in its Type box.
    pub fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
            || self
                .typing
                .as_ref()
                .is_some_and(|field| field.focus_handle(cx).is_focused(window))
    }

    /// The call is over: the pane no longer shows, though an answer still coming may land.
    pub fn ended(&self) -> bool {
        self.call.ended()
    }

    fn shown(&self) -> Shown {
        let (said, current) = self.call.caption();
        Shown {
            state: self.call.state(),
            heard: self.call.heard.clone(),
            said: said.to_string(),
            current,
            problem: self.call.problem.clone(),
            muted: self.call.muted(),
        }
    }

    /// Change the call, do what it asks, and redraw what changed.
    fn act(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Call, i64)) {
        let before = self.shown();
        let now = self.now(cx);
        change(&mut self.call, now);
        loop {
            let commands = self.call.take_commands();
            if commands.is_empty() {
                break;
            }
            for command in commands {
                self.run(command, cx);
            }
        }
        if let Some(level) = self.call.take_level() {
            self.level.set(level);
        }
        let state = self.call.state();
        self.mark.update(cx, |mark, cx| mark.set_state(state, cx));
        if self.shown() != before {
            cx.notify();
        }
        if !self.landed
            && let Some(record) = self.call.record()
        {
            self.landed = true;
            let writes = record
                .messages
                .iter()
                .filter(|message| matches!(message, Message::PendingAction { .. }))
                .cloned()
                .collect();
            cx.emit(VoiceEvent::Ended {
                summary: summarize(&record),
                writes,
            });
        }
    }

    fn run(&mut self, command: Command, cx: &mut Context<Self>) {
        match command {
            Command::Open { opening } => {
                let Hearing { mut events, _stop } = self.senses.hear();
                self._hearing = Some(cx.spawn(async move |this, cx| {
                    // Held while the ears are open: dropping this task closes the microphone.
                    let _stop = _stop;
                    while let Some(heard) = events.next().await {
                        if this.update(cx, |pane, cx| pane.heard(opening, heard, cx)).is_err() {
                            break;
                        }
                    }
                }));
            }
            Command::Close => self._hearing = None,
            Command::Ask { turn, words } => {
                let conversation = match &self.target {
                    Target::Assistant { conversation } => conversation.as_deref(),
                    Target::Relay { place } => {
                        self.relaying = Some((turn, AnswerStream::brief(place)));
                        self.latency = Some((turn, Latency::asked(Instant::now())));
                        return cx.emit(VoiceEvent::Relay { turn, words });
                    }
                };
                let body = rules::voice_ask_body(&words, conversation);
                let nexus_desktop_models::agent::Stream { mut chunks, _stop } =
                    self.senses.ask(nexus_desktop_models::agent::Call::Ask { body });
                self.latency = Some((turn, Latency::asked(Instant::now())));
                let task = cx.spawn(async move |this, cx| {
                    let _stop = _stop;
                    let mut reading = AskReading::default();
                    while let Some(chunk) = chunks.next().await {
                        let last = matches!(
                            chunk,
                            nexus_desktop_models::agent::Chunk::End | nexus_desktop_models::agent::Chunk::Broken
                        );
                        let read = reading.chunk(chunk);
                        if this.update(cx, |pane, cx| pane.read(turn, read, cx)).is_err() {
                            return;
                        }
                        if last {
                            break;
                        }
                    }
                    let reply = reading.finish();
                    if let Err(error) = this.update(cx, |pane, cx| pane.answered(turn, reply, cx)) {
                        eprintln!("nexus-desktop-gpui: voice: the answer came after the pane closed: {error}");
                    }
                });
                let call = &self.call;
                self._asking.retain(|(asked, _)| call.waits_for(*asked));
                self._asking.push((turn, task));
            }
            Command::Speak { turn, text } => {
                self.words = None;
                if !self.speaker.speak(&text) {
                    self._speaking = None;
                    let now = self.now(cx);
                    self.call.spoken(turn, now);
                    return;
                }
                self.call.word(turn);
                self._speaking = Some(cx.spawn(async move |this, cx| {
                    let started = cx.background_executor().now();
                    let mut pulsed = started;
                    loop {
                        cx.background_executor().timer(SPEAKING_POLL).await;
                        let now = cx.background_executor().now();
                        let go = this.update(cx, |pane, cx| {
                            let speaking = pane.speaker.speaking() || now.duration_since(started) < SPEECH_GRACE;
                            let pulse = pane.follow_voice(turn, cx);
                            if !speaking {
                                pane.act(cx, |call, now| call.spoken(turn, now));
                                return false;
                            }
                            // A voice with no meter and no words pulses the level on its own.
                            if pulse && now.duration_since(pulsed) >= PULSE {
                                pulsed = now;
                                pane.act(cx, |call, _| call.word(turn));
                            }
                            true
                        });
                        if !go.unwrap_or(false) {
                            break;
                        }
                    }
                }));
            }
            Command::More { text, .. } => self.speaker.more(&text),
            Command::Finish { .. } => self.speaker.close(),
            Command::Hush => {
                self.speaker.stop();
                self._speaking = None;
            }
            Command::Later { timer, ms } => {
                let task = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(ms)).await;
                    this.update(cx, |pane, cx| pane.act(cx, |call, now| call.fired(timer, now)))
                        .ok();
                });
                match timer {
                    Timer::Yield(_) => self._yield = Some(task),
                    Timer::Retry(_) => self._retry = Some(task),
                }
            }
        }
    }

    /// The debug log's waits: `turn`'s answer gave text, and maybe whole sentences.
    fn note_latency(&mut self, turn: u64, text: bool, sentences: bool) {
        if let Some((asked, latency)) = self.latency.as_mut()
            && *asked == turn
        {
            let now = Instant::now();
            if text {
                latency.text(now);
            }
            if sentences {
                latency.sentence(now);
            }
        }
    }

    /// What one chunk of `turn`'s answer gave: its conversation, and the sentences the voice says now.
    fn read(&mut self, turn: u64, read: Read, cx: &mut Context<Self>) {
        self.note_latency(turn, read.text, !read.sentences.is_empty());
        if let Some(conversation) = read.kept {
            self.keep(conversation, cx);
        }
        if !read.sentences.is_empty() {
            self.act(cx, |call, _| {
                for sentence in &read.sentences {
                    call.streamed(turn, sentence);
                }
            });
        }
    }

    /// Follow the voice of `turn` for one frame: the words it began go to the caption, its loudness to the ring.
    /// Whether it gives neither, so the level must pulse on its own.
    fn follow_voice(&mut self, turn: u64, cx: &mut Context<Self>) -> bool {
        let progress = self.speaker.progress();
        if let Some((asked, latency)) = self.latency.as_mut()
            && *asked == turn
        {
            latency.voice(progress.first_bytes, progress.first_sound);
            if let Some(line) = latency.take_line() {
                log::debug!("{line}");
            }
        }
        if let Some(loudness) = progress.loudness {
            self.level.set(loudness);
        }
        if let Some(words) = progress.words
            && self.words != Some(words)
        {
            let pulse = progress.loudness.is_none() && self.words.is_some_and(|before| words > before);
            self.words = Some(words);
            self.act(cx, |call, _| {
                call.progress(turn, words);
                // The system voice has no meter: each word it starts pulses the ring.
                if pulse {
                    call.word(turn);
                }
            });
        }
        progress.words.is_none() && progress.loudness.is_none()
    }

    fn heard(&mut self, opening: u64, heard: Heard, cx: &mut Context<Self>) {
        self.act(cx, |call, now| match heard {
            Heard::Opened => call.ears_opened(opening, now),
            Heard::Failed(problem) => call.ears_failed(opening, problem),
            Heard::Words(words) => call.heard_words(&words, now),
            Heard::Turn(said) => call.heard_turn(&said, now),
            Heard::Level(value) => call.heard_level(value, now),
            Heard::Lost => call.heard_lost(),
        });
    }

    /// The answer to `turn`: the agent API's, or, for a relayed turn, why it ends without its place's answer (it was
    /// not sent, or is no longer followed). A late or stale one changes nothing.
    pub fn answered(&mut self, turn: u64, reply: VoiceReply, cx: &mut Context<Self>) {
        if matches!(self.target, Target::Assistant { .. }) {
            return self.act(cx, |call, now| call.answered(turn, reply, now));
        }
        self.relaying.take_if(|(relayed, _)| *relayed == turn);
        self.act(cx, |call, now| call.relay_ended(turn, reply, now));
    }

    /// What `turn`'s place shows of its answer now, as it streams: its prose is said sentence by sentence within the
    /// brief's budget, a pause lets the call think, a card is said once, and the end says the last line.
    pub fn relayed(&mut self, turn: u64, answer: Answer, cx: &mut Context<Self>) {
        let Some((_, stream)) = self.relaying.as_mut().filter(|(relayed, _)| *relayed == turn) else {
            return;
        };
        let said = stream.read(answer);
        if said.end.is_some() {
            self.relaying = None;
        }
        self.note_latency(turn, said.text, !said.sentences.is_empty());
        self.act(cx, |call, now| {
            for sentence in &said.sentences {
                call.streamed(turn, sentence);
            }
            if let Some(line) = &said.waiting {
                call.waits(turn, line);
            }
            if said.paused {
                call.paused(turn);
            }
            if let Some(reply) = said.end {
                call.relay_ended(turn, reply, now);
            }
        });
    }

    fn keep(&mut self, conversation: String, cx: &mut Context<Self>) {
        let Target::Assistant { conversation: kept } = &mut self.target else {
            return;
        };
        if kept.as_deref() != Some(conversation.as_str()) {
            *kept = Some(conversation.clone());
            cx.emit(VoiceEvent::Kept(conversation));
        }
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.act(cx, |call, now| call.toggle_mute(now));
    }

    /// Talk over Nexus (Space).
    pub fn interrupt(&mut self, cx: &mut Context<Self>) {
        self.act(cx, |call, _| call.interrupt());
    }

    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.act(cx, |call, _| call.retry());
    }

    /// Leave voice (Esc or End). What was said lands in the thread once an answer still coming has landed.
    pub fn end(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        self.act(cx, |call, now| call.end(now));
        cx.notify();
    }

    /// Type: a box under the captions, its words asked as a turn.
    fn toggle_typing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.typing.take().is_some() {
            self._subscriptions.clear();
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Type to Nexus"));
        field.update(cx, |state, cx| state.focus(window, cx));
        self._subscriptions = vec![
            cx.subscribe_in(&field, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.send_typed(window, cx);
                }
            }),
        ];
        self.typing = Some(field);
        cx.notify();
    }

    fn send_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = &self.typing else { return };
        let words = field.read(cx).value().trim().to_string();
        if words.is_empty() {
            return;
        }
        field.update(cx, |state, cx| state.set_value("", window, cx));
        self.act(cx, |call, now| call.type_words(&words, now));
    }

    /// Type, as the tests type it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn type_words(&mut self, words: &str, cx: &mut Context<Self>) {
        self.act(cx, |call, now| call.type_words(words, now));
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.modified() {
            return;
        }
        match keystroke.key.as_str() {
            "escape" => {
                if self
                    .typing
                    .as_ref()
                    .is_some_and(|field| field.focus_handle(cx).is_focused(window))
                {
                    self.toggle_typing(window, cx);
                } else {
                    self.end(cx);
                }
                cx.stop_propagation();
            }
            // Space talks over Nexus, only with the pane itself focused: in the box or on a button it is theirs.
            "space" if self.focus.is_focused(window) && self.call.state() == VoiceState::Speaking => {
                self.interrupt(cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

/// The composer's voice button (A18), before the send circle: quiet until hovered, as Nexus UI's `composer-voice`;
/// dimmed while a call is open. The Assistant's composer and a Code session's place it; each adds its own click.
pub fn button(id: &'static str, in_call: bool, palette: nexus_desktop_ui::palette::Palette) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .size(px(nexus_desktop_ui::composer_parts::TOOL_SIZE))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .when(in_call, |button| button.opacity(0.4))
        .when(!in_call, |button| {
            button.cursor_pointer().hover(|style| style.bg(palette.hover))
        })
        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Talk to Nexus").build(window, cx))
        .child(Icon::new(Lucide::AudioLines).size(px(15.)).text_color(palette.muted))
}

/// One of Mute · Type · End at the foot (`.voice-pane-button`): a round disc with its icon and a hairline, its name
/// under it. End's disc is filled, the only filled button (A18). `on` shades the disc while it holds (muted, the box
/// open).
fn foot_button(
    id: &'static str,
    icon: Lucide,
    name: &'static str,
    filled: bool,
    on: bool,
    palette: nexus_desktop_ui::palette::Palette,
) -> Stateful<Div> {
    let disc = div()
        .debug_selector(move || format!("{id}-disc"))
        .size(px(DISC))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .map(|disc| {
            if filled {
                disc.bg(palette.primary)
                    .group_hover(id, |style| style.opacity(0.9))
                    .child(Icon::new(icon).size(px(18.)).text_color(palette.primary_foreground))
            } else {
                disc.border_1()
                    .border_color(palette.border)
                    .when(on, |disc| disc.bg(palette.hover))
                    .group_hover(id, |style| style.bg(palette.hover))
                    .child(Icon::new(icon).size(px(18.)).text_color(palette.strong))
            }
        });
    v_flex()
        .id(id)
        .debug_selector(move || id.to_string())
        .group(id)
        .flex_none()
        .items_center()
        .gap(px(8.))
        .text_size(px(13.))
        .text_color(palette.muted)
        .cursor_pointer()
        .child(disc)
        .child(div().debug_selector(move || format!("{id}-name")).child(name))
}

/// Send, in the Type box: a small pill with a hairline (`.voice-type .voice-pane-button`).
fn send_pill(palette: nexus_desktop_ui::palette::Palette) -> Stateful<Div> {
    h_flex()
        .id("voice-type-send")
        .debug_selector(|| "voice-type-send".into())
        .flex_none()
        .h(px(36.))
        .px(px(16.))
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(palette.border)
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.strong)
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
}

/// The fade over the top of Nexus's caption: the pane's ground to clear, one line tall, drawn only while older lines
/// are cut above (`.voice-caption-words`' mask). The words under it fade out instead of being cut through.
fn caption_fade(cut: bool, ground: Hsla) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(SAID_LINE))
        .when(cut, |fade| {
            fade.debug_selector(|| "voice-caption-fade".into()).bg(linear_gradient(
                180.,
                linear_color_stop(ground, 0.),
                linear_color_stop(ground.opacity(0.), 1.),
            ))
        })
}

/// Whether Nexus's caption starts above its room: `text` is the caption's bounds, `room_top` the top of its room.
pub(crate) fn cut_above(text: Bounds<Pixels>, room_top: Pixels) -> bool {
    text.top() < room_top - px(0.5)
}

impl Render for VoicePane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = nexus_desktop_ui::palette::current(cx);
        let state = self.call.state();
        let label = |text: &'static str| div().text_size(px(11.)).text_color(palette.faint).child(text);
        let link = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .text_color(palette.muted)
                .underline()
                .cursor_pointer()
                .hover(|style| style.text_color(palette.strong))
                .child(text)
        };
        let problem = self.call.problem.clone().map(|problem| {
            // The system refused the microphone: the way there, as dictation's note has it (`workspace/mic.rs`).
            let denied = problem == super::call::DENIED;
            h_flex()
                .id("voice-problem")
                .debug_selector(|| "voice-problem".into())
                .flex_wrap()
                .gap_x(px(8.))
                .gap_y(px(4.))
                .text_size(px(13.))
                .text_color(palette.faint)
                .child(problem)
                .when(denied, |line| {
                    line.child(
                        nexus_desktop_ui::note_link::link("voice-open-privacy", "Open System Settings", palette)
                            .debug_selector(|| "voice-open-privacy".into())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !nexus_desktop_services::microphones::open_privacy_settings() {
                                    this.call.problem = Some("Nexus couldn't open the system settings.".into());
                                }
                                cx.notify();
                            })),
                    )
                })
                .when(state == VoiceState::PoorConnection, |line| {
                    line.child(link("voice-switch-to-text", "Switch to text?").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.end(cx);
                            cx.emit(VoiceEvent::SwitchToText);
                        },
                    )))
                })
                .when(state == VoiceState::CantHear, |line| {
                    line.child(
                        link("voice-try-again", "Try again").on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                    )
                })
                .when(denied, |line| {
                    line.child(
                        link("voice-type-instead", "Type instead").on_click(cx.listener(|this, _, _, cx| {
                            this.end(cx);
                            cx.emit(VoiceEvent::SwitchToText);
                        })),
                    )
                })
        });
        let muted = self.call.muted();
        let (said, current) = self.call.caption();
        let said = said.to_string();
        let said_text = StyledText::new(said.clone()).with_highlights(current.map(|word| {
            (
                word,
                HighlightStyle {
                    background_color: Some(palette.hover),
                    ..HighlightStyle::default()
                },
            )
        }));
        let ground = nexus_desktop_ui::frost::cover(&palette);
        let cut = self.said_cut.get();
        // The caption's layout says whether its top is cut; the next frame draws the fade (or drops it).
        let watch_cut = {
            let said_cut = self.said_cut.clone();
            let pane = cx.entity().downgrade();
            move |children: Vec<Bounds<Pixels>>, _: &mut Window, cx: &mut App| {
                let [said, room_top, ..] = children.as_slice() else {
                    return;
                };
                let now = cut_above(*said, room_top.top());
                if said_cut.replace(now) != now {
                    let pane = pane.clone();
                    cx.defer(move |cx| {
                        pane.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            }
        };
        let column = v_flex()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .max_w(px(COLUMN_MAX))
            .pt(px(12.))
            .px(px(24.))
            .pb(px(20.))
            .child(
                // The mode pill, as the web's: voice is on, and a click (or Esc) leaves it.
                h_flex()
                    .id("voice-head")
                    .debug_selector(|| "voice-head".into())
                    .flex_none()
                    .min_h(px(32.))
                    .justify_end()
                    .child(
                        h_flex()
                            .id("voice-mode")
                            .debug_selector(|| "voice-mode".into())
                            .h(px(28.))
                            .px(px(10.))
                            .gap(px(6.))
                            .rounded_full()
                            .bg(palette.hover)
                            .text_size(px(13.))
                            .text_color(palette.strong)
                            .cursor_pointer()
                            .hover(|style| style.bg(palette.selected))
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(
                                    "Leave voice and keep the conversation (Esc)",
                                )
                                .build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.end(cx)))
                            .child(Icon::new(Lucide::Mic).size(px(14.)).text_color(palette.strong))
                            .child("Voice")
                            .child(div().text_size(px(12.)).text_color(palette.faint).child("esc")),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h(px(CENTER_MIN))
                    .items_center()
                    .justify_center()
                    .gap(px(4.))
                    .child(self.mark.clone())
                    .child(
                        div()
                            .id("voice-word")
                            .debug_selector(|| "voice-word".into())
                            .text_size(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            // Each state's word fades in, as the mark cross-fades to it.
                            .child(nexus_desktop_ui::motion::fade_in(
                                div().child(state.word()),
                                ElementId::NamedInteger("voice-word-fade".into(), state as u64),
                            )),
                    ),
            )
            .child(
                v_flex()
                    .id("voice-captions")
                    .debug_selector(|| "voice-captions".into())
                    .flex_basis(px(CAPTIONS_ROOM))
                    .flex_grow_0()
                    .flex_shrink(1.)
                    .min_h(px(0.))
                    .overflow_hidden()
                    .gap(px(10.))
                    .when(!self.call.heard.is_empty(), |captions| {
                        captions.child(
                            v_flex()
                                .id("voice-caption-you")
                                .debug_selector(|| "voice-caption-you".into())
                                .flex_none()
                                .child(label("You"))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .line_height(relative(1.45))
                                        .text_color(palette.muted)
                                        .line_clamp(HEARD_LINES)
                                        .text_ellipsis()
                                        .child(self.call.heard.clone()),
                                ),
                        )
                    })
                    .when(!said.is_empty(), |captions| {
                        captions.child(
                            v_flex()
                                .id("voice-caption-nexus")
                                .debug_selector(|| "voice-caption-nexus".into())
                                .flex_shrink(1.)
                                .min_h(px(0.))
                                .child(label("Nexus"))
                                // Live captions: the words the voice has begun, the one it says now marked; the rest
                                // does not show yet. The box is bottom-aligned and clips the older lines above, which
                                // glide up as a line comes. The whole answer is in the thread and the call's card.
                                .child(
                                    v_flex()
                                        .on_children_prepainted(watch_cut)
                                        .id("voice-caption-said-room")
                                        .debug_selector(|| "voice-caption-said-room".into())
                                        .relative()
                                        .flex_shrink(1.)
                                        .min_h(px(0.))
                                        .max_h(px(SAID_LINES * SAID_LINE))
                                        .overflow_hidden()
                                        .justify_end()
                                        .child(nexus_desktop_ui::motion::settle_up(
                                            "voice-caption-said-settle",
                                            div()
                                                .id("voice-caption-said")
                                                .debug_selector(|| "voice-caption-said".into())
                                                .flex_none()
                                                .text_size(px(16.))
                                                .line_height(px(SAID_LINE))
                                                .text_color(palette.strong)
                                                .child(said_text)
                                                .into_any_element(),
                                        ))
                                        .child(caption_fade(cut, ground)),
                                ),
                        )
                    })
                    .children(problem.map(|line| line.flex_none()))
                    .when(muted && self.call.problem.is_none(), |captions| {
                        captions.child(
                            div()
                                .flex_none()
                                .text_size(px(13.))
                                .text_color(palette.faint)
                                .child("Muted. Unmute to talk."),
                        )
                    })
                    .children(self.typing.clone().map(|field| {
                        h_flex()
                            .id("voice-type-box")
                            .flex_none()
                            .debug_selector(|| "voice-type-box".into())
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .h(px(36.))
                                    .px(px(12.))
                                    .flex()
                                    .items_center()
                                    .rounded_full()
                                    .bg(palette.raised)
                                    .border_1()
                                    .border_color(palette.border)
                                    .text_size(px(14.))
                                    .child(Input::new(&field).appearance(false)),
                            )
                            .child(
                                send_pill(palette)
                                    .on_click(cx.listener(|this, _, window, cx| this.send_typed(window, cx)))
                                    .child("Send"),
                            )
                    })),
            )
            .child(
                h_flex()
                    .id("voice-foot")
                    .debug_selector(|| "voice-foot".into())
                    .flex_none()
                    .pt(px(28.))
                    .items_start()
                    .justify_center()
                    .gap(px(FOOT_GAP))
                    .child(
                        foot_button(
                            "voice-mute",
                            if muted { Lucide::MicOff } else { Lucide::Mic },
                            if muted { "Unmute" } else { "Mute" },
                            false,
                            muted,
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx))),
                    )
                    .child(
                        foot_button(
                            "voice-type",
                            Lucide::Keyboard,
                            "Type",
                            false,
                            self.typing.is_some(),
                            palette,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_typing(window, cx))),
                    )
                    .child(
                        foot_button("voice-end", Lucide::X, "End", true, false, palette)
                            .on_click(cx.listener(|this, _, _, cx| this.end(cx))),
                    ),
            )
            .child(
                div()
                    .id("voice-hint")
                    .debug_selector(|| "voice-hint".into())
                    .flex_none()
                    .mt(px(14.))
                    .text_center()
                    .text_size(px(12.5))
                    .text_color(palette.faint)
                    .child(if muted {
                        "Muted · Unmute to talk"
                    } else {
                        "Open mic · Space talks over Nexus"
                    }),
            );
        v_flex()
            .id("voice-pane")
            .debug_selector(|| "voice-pane".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .overflow_hidden()
            .items_center()
            .bg(ground)
            .text_color(palette.foreground)
            .child(column)
    }
}

#[cfg(test)]
#[path = "pane_tests.rs"]
mod tests;
