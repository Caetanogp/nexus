//! Dictation's state: whether the mic listens, which field and side chat it belongs to, the voice's levels and the
//! privacy note's bookkeeping. The app's `workspace/mic.rs` runs a dictation on the Workspace; the look of it is
//! [`crate::mic_view`].

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui_kit::component::input::TextareaState;
use gpui_kit::*;

use nexus_desktop_services::microphones::{Choice, Microphones};

/// The bars in the pill.
pub const BARS: usize = 22;
/// Said once per device, the first time the person dictates, so they know where their voice goes.
pub const PRIVACY: &str = "While you dictate, your voice goes to our speech-to-text provider. It keeps no audio.";

/// The note when dictation listens and the microphone gives only silence: a muted or wrong input, most often.
pub const SILENT: &str = "No sound is coming from this microphone.";

/// How long dictation listens to silence before it says so.
pub const SILENT_AFTER: Duration = Duration::from_secs(4);

/// What a level that arrived means for the note about a silent microphone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Silence {
    /// Nothing changes.
    Same,
    /// Nothing but silence since dictation began to listen, for [`SILENT_AFTER`]: say so.
    Say,
    /// The first sound of this dictation: a note about silence goes away.
    Broken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mic {
    Idle,
    /// Asked for the token and the microphone; nothing heard yet.
    Starting,
    Listening,
    /// The microphone or the service said no; the button shows it until the next try.
    Refused,
}

/// Which of a conversation's fields dictates: its composer (with the reply box over a passage), or the editor in a sent
/// message's place (`message_editor.rs`). The session and a side chat each have both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Composer,
    Editor,
}

/// A dictation's state in the window. `S` is the side chat's entity type (the app's `SideChat`), named by the app so
/// this crate needs no window type.
pub struct MicState<S: 'static> {
    pub mic: Mic,
    pub id: u64,
    pub handle: Option<nexus_desktop_services::dictation::Dictation>,
    pub levels: VecDeque<f32>,
    pub started: Option<Instant>,
    /// Whether this dictation's microphone has given any sound yet.
    pub heard: bool,
    /// The composer's text on either side of the caret when dictation began.
    pub before: String,
    pub after: String,
    /// The composer's text as dictation last set it. After a stop, late words land only while it is unchanged.
    pub last: String,
    /// Whether the note was shown alongside a dictation that started, in this run or on this device before. Read from
    /// disk once, at the first dictation.
    pub told_privacy: Option<bool>,
    pub _tick: Option<Task<()>>,
    /// The system's microphones, read each time the menu opens; None while they are read.
    pub microphones: Option<Microphones>,
    /// The chosen microphone, as saved on this computer; None for the system default.
    pub choice: Option<Choice>,
    /// What the note under the composer offers after its words, while the note is dictation's.
    pub link: Option<NoteLink>,
    pub _listing: Option<Task<()>>,
    /// Where the words go when not in the composer: a stacked reply's box (`stacked_replies.rs`), or a side chat's
    /// composer.
    pub target: Option<Entity<TextareaState>>,
    /// The side chat whose composer dictates, while the dictation is its: its composer shows the pill and the note.
    pub side: Option<WeakEntity<S>>,
    /// The field that dictates, in the session or in the side chat `side`.
    pub field: Field,
    /// The side chat whose microphone menu is open.
    pub side_menu: Option<WeakEntity<S>>,
    /// The field whose microphone menu is open, while one is (the session's `Overlay::MicMenu`, or `side_menu`).
    pub menu_field: Field,
}

/// The action a dictation note ends with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteLink {
    /// Open the microphone menu: no microphone, or the chosen one is not connected.
    Choose,
    /// Open the system's microphone permission (or, on Linux, its sound settings): the microphone was refused.
    Privacy,
}

impl NoteLink {
    pub fn label(self) -> &'static str {
        match self {
            NoteLink::Choose => "Choose a microphone",
            NoteLink::Privacy => "Open System Settings",
        }
    }
}

/// The note when the chosen microphone is not connected and dictation uses the default.
pub fn fell_back_note(wanted: &str, using: Option<&str>) -> String {
    format!(
        "{wanted} isn't connected. Using {}.",
        using.unwrap_or("the system default")
    )
}

/// The link a dictation problem's note offers.
pub fn problem_link(problem: nexus_desktop_services::dictation::Problem) -> Option<NoteLink> {
    use nexus_desktop_services::dictation::Problem;
    match problem {
        Problem::NoMicrophone => Some(NoteLink::Choose),
        Problem::Denied => Some(NoteLink::Privacy),
        Problem::Unavailable | Problem::Failed => None,
    }
}

impl<S: 'static> MicState<S> {
    // `new` reads the saved microphone from disk, so no `Default` that would hide that.
    #[allow(clippy::new_without_default)]
    pub fn new() -> MicState<S> {
        MicState {
            mic: Mic::Idle,
            id: 0,
            handle: None,
            levels: VecDeque::from(vec![0.; BARS]),
            started: None,
            heard: false,
            before: String::new(),
            after: String::new(),
            last: String::new(),
            told_privacy: None,
            _tick: None,
            microphones: None,
            choice: nexus_desktop_services::paths::dictation_microphone(),
            link: None,
            _listing: None,
            target: None,
            side: None,
            field: Field::Composer,
            side_menu: None,
            menu_field: Field::Composer,
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self.mic, Mic::Starting | Mic::Listening)
    }

    /// Whether the dictation is the side chat `chat`'s, or with None, the session's (its composer, reply box or editor).
    pub fn owned_by(&self, chat: Option<EntityId>) -> bool {
        self.side.as_ref().map(|side| side.entity_id()) == chat
    }

    /// Whether the dictation is `field`'s, in the side chat `chat` or, with None, in the session.
    pub fn owns(&self, chat: Option<EntityId>, field: Field) -> bool {
        self.owned_by(chat) && self.field == field
    }

    /// Whether `field` dictates now, in the side chat `chat` or, with None, in the session.
    pub fn listening_in(&self, chat: Option<EntityId>, field: Field) -> bool {
        self.busy() && self.owns(chat, field)
    }

    /// Whether the side chat `chat`'s microphone menu is open.
    pub fn side_menu_open(&self, chat: EntityId) -> bool {
        self.side_menu.as_ref().is_some_and(|menu| menu.entity_id() == chat)
    }

    /// A level arrived at `now`. A silent chunk is all zeros: a microphone that works gives some noise even in a quiet
    /// room, and one that is muted, or not the one the person talks into, gives none.
    pub fn hear(&mut self, level: f32, now: Instant) -> Silence {
        if level > 0. {
            let first = !self.heard;
            self.heard = true;
            return if first { Silence::Broken } else { Silence::Same };
        }
        let long = self
            .started
            .is_some_and(|started| now.saturating_duration_since(started) >= SILENT_AFTER);
        if self.mic == Mic::Listening && !self.heard && long {
            Silence::Say
        } else {
            Silence::Same
        }
    }

    /// Whether this dictation shows the privacy note: it has not yet been shown with a dictation that started, in this
    /// run or on this device (`told_on_device`, read once).
    pub fn privacy_note_due(&mut self, told_on_device: impl FnOnce() -> bool) -> bool {
        !*self.told_privacy.get_or_insert_with(told_on_device)
    }

    /// The dictation started listening with the note up: the person has been told. True only the first time, when the
    /// device should remember it. A dictation that fails before it listens (no microphone, denied, no service) does
    /// not count, so the next one that streams voice still shows the note (as Nexus UI marks it only on `listening`).
    pub fn privacy_note_heard(&mut self) -> bool {
        if self.told_privacy == Some(false) {
            self.told_privacy = Some(true);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type MicState = super::MicState<()>;
    // `gpui_kit::*` brings GPUI's own `test` attribute, which expands to `#[test]` again.
    use core::prelude::v1::test;

    fn listening_since(started: Instant) -> MicState {
        let mut state = MicState::new();
        state.mic = Mic::Listening;
        state.started = Some(started);
        state
    }

    #[test]
    fn a_microphone_that_gives_only_silence_is_named_after_a_while() {
        let start = Instant::now();
        let mut state = listening_since(start);
        assert_eq!(
            state.hear(0., start + SILENT_AFTER - Duration::from_millis(1)),
            Silence::Same
        );
        assert_eq!(state.hear(0., start + SILENT_AFTER), Silence::Say);
        // Still silent: the note stays.
        assert_eq!(state.hear(0., start + SILENT_AFTER * 2), Silence::Say);
    }

    #[test]
    fn the_first_sound_takes_the_silent_note_away_and_it_does_not_come_back() {
        let start = Instant::now();
        let mut state = listening_since(start);
        assert_eq!(state.hear(0., start + SILENT_AFTER), Silence::Say);
        assert_eq!(state.hear(0.02, start + SILENT_AFTER), Silence::Broken);
        assert_eq!(state.hear(0.02, start + SILENT_AFTER), Silence::Same);
        // A pause between words is not a silent microphone.
        assert_eq!(state.hear(0., start + SILENT_AFTER * 3), Silence::Same);
    }

    #[test]
    fn silence_before_listening_or_after_a_stop_says_nothing() {
        let start = Instant::now();
        let mut state = MicState::new();
        state.mic = Mic::Starting;
        assert_eq!(state.hear(0., start + SILENT_AFTER), Silence::Same);
        let mut state = listening_since(start);
        state.mic = Mic::Idle;
        assert_eq!(state.hear(0., start + SILENT_AFTER), Silence::Same);
    }

    #[test]
    fn a_dictation_that_fails_before_listening_still_owes_the_privacy_note() {
        let mut state = MicState::new();
        let mut reads = 0;
        // First press on a device that never showed it: the note shows.
        assert!(state.privacy_note_due(|| {
            reads += 1;
            false
        }));
        // The service says no (Denied, NoMicrophone, Unavailable): nothing marks it, so the next press shows it again.
        assert!(state.privacy_note_due(|| unreachable!("the device is read once")));
        assert_eq!(reads, 1);
        // That one listens: told now, and the device remembers it once.
        assert!(state.privacy_note_heard());
        assert!(!state.privacy_note_heard());
        assert!(!state.privacy_note_due(|| unreachable!()));
    }

    /// One dictation in the window: only the composer it belongs to shows the pill or the refusal.
    #[test]
    fn only_the_dictating_composer_shows_it() {
        let mut state = MicState::new();
        assert!(state.owned_by(None));
        let side = Some(EntityId::from(7u64));
        state.mic = Mic::Listening;
        assert!(state.look(None, Field::Composer, false).listening);
        assert!(!state.look(side, Field::Composer, false).listening);
        state.mic = Mic::Refused;
        assert!(state.look(None, Field::Composer, false).refused);
        assert!(!state.look(side, Field::Composer, true).refused);
        assert!(state.look(side, Field::Composer, true).menu_open);
    }

    /// The editor in a message's place and the composer under it each show only their own dictation and menu.
    #[test]
    fn the_editor_and_its_composer_show_only_their_own_dictation() {
        let mut state = MicState::new();
        state.mic = Mic::Listening;
        state.field = Field::Editor;
        assert!(state.listening_in(None, Field::Editor));
        assert!(!state.listening_in(None, Field::Composer));
        assert!(state.look(None, Field::Editor, false).listening);
        assert!(!state.look(None, Field::Composer, false).listening);
        // One menu at a time: the open one is the field's that opened it.
        state.menu_field = Field::Editor;
        assert!(state.look(None, Field::Editor, true).menu_open);
        assert!(!state.look(None, Field::Composer, true).menu_open);
        // A refusal shows on the editor's mic only.
        state.mic = Mic::Refused;
        assert!(state.look(None, Field::Editor, false).refused);
        assert!(!state.look(None, Field::Composer, false).refused);
        // The pill's motion is each field's own, so both can be drawn at once.
        assert_ne!(
            state.look(None, Field::Editor, false).field,
            state.look(None, Field::Composer, false).field
        );
    }

    /// A side chat's editor dictating is not the session's editor, nor the side chat's composer.
    #[test]
    fn a_side_chats_editor_owns_only_its_own_dictation() {
        let mut state = MicState::new();
        state.mic = Mic::Starting;
        state.field = Field::Editor;
        state.side = Some(WeakEntity::new_invalid());
        let chat = state.side.as_ref().map(|side| side.entity_id());
        assert!(state.listening_in(chat, Field::Editor));
        assert!(!state.listening_in(chat, Field::Composer));
        assert!(!state.listening_in(None, Field::Editor));
        assert!(!state.look(None, Field::Editor, false).listening);
    }

    /// A missing or refused microphone says how to fix it, and the note ends with the fix.
    #[test]
    fn a_missing_or_refused_microphone_says_how_to_fix_it() {
        use nexus_desktop_services::dictation::Problem;
        assert_eq!(
            Problem::NoMicrophone.message(),
            "No microphone found. Connect one, then try again."
        );
        assert_eq!(problem_link(Problem::NoMicrophone), Some(NoteLink::Choose));
        assert_eq!(problem_link(Problem::Denied), Some(NoteLink::Privacy));
        assert_eq!(problem_link(Problem::Failed), None);
        assert_eq!(
            fell_back_note("USB Mic", None),
            "USB Mic isn't connected. Using the system default."
        );
    }

    #[test]
    fn a_device_that_was_told_shows_no_note_and_writes_nothing() {
        let mut state = MicState::new();
        assert!(!state.privacy_note_due(|| true));
        assert!(!state.privacy_note_heard());
    }
}
