//! Dictation in the composer, as the Nexus app's (`ui/src/components/nexus-ui/dictation/mic-button.tsx`,
//! `kit/src/dictation.ts`): the mic button grows into a pill while it listens, with a blinking dot, the voice's level
//! as bars, a timer and a stop button. The words go in where the caret was, live, and stay in the composer to read
//! over before sending. Gateway's voice token says where to stream ([`crate::dictation`]). The side chat's composer
//! dictates through the same state (`mic_actions.rs`); both draw it with `mic_view.rs`.

use crate::workspace::overlay::{Overlay, OverlaySlot};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Position, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Workspace;
use super::side_chat::SideChat;
use crate::dictation::{DictationEvent, compose};
use crate::microphones::Choice;
use crate::palette::Palette;
pub(super) use crate::voice::mic::{
    BARS, Field, Mic, NoteLink, PRIVACY, SILENT, Silence, fell_back_note, problem_link,
};

/// The window's dictation state, its side chats named.
pub(super) type MicState = crate::voice::mic::MicState<SideChat>;

impl Workspace {
    /// The session composer's mic: stop its dictation, or start one there (a side chat's ends first).
    pub(super) fn toggle_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dictation.listening_in(None, Field::Composer) {
            self.stop_dictation(cx);
        } else {
            self.start_dictation_into(None, window, cx);
        }
    }

    /// The mic of the editor in a sent message's place, in the session or the open Gateway chat: stop its dictation, or
    /// start one into `input` (another field's ends first).
    pub(super) fn toggle_edit_dictation(
        &mut self,
        input: Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dictation.listening_in(None, Field::Editor) {
            self.stop_dictation(cx);
        } else {
            self.start_dictating(Some(input), Field::Editor, window, cx);
        }
    }

    /// A message's editor opened: the composer goes quiet, so its dictation stops. Its words stay, and the last ones
    /// still land there.
    pub(super) fn quiet_composer_dictation(&mut self, cx: &mut Context<Self>) {
        if self.dictation.listening_in(None, Field::Composer) {
            self.stop_dictation(cx);
        }
    }

    /// The editor in the session or the Gateway chat sends or closes: its dictation ends now, keeping what is already
    /// in it.
    pub(super) fn cancel_edit_dictation(&mut self) {
        if self.dictation.owns(None, Field::Editor) {
            self.drop_dictation();
        }
    }

    /// The editor field open in the session or the open Gateway chat, if any.
    fn edit_input(&self) -> Option<&Entity<TextareaState>> {
        let session = match &self.view {
            super::View::Code(view) => view.editing.as_ref().map(|editing| &editing.input),
            _ => None,
        };
        session.or_else(|| {
            self.chat_edits
                .rewind
                .as_ref()
                .and_then(|open| open.editor.as_ref())
                .map(|(input, _)| input)
        })
    }

    /// The editor that dictates closed some other way (another session or chat opened, the side chat moved on).
    fn dictating_editor_gone(&self, cx: &App) -> bool {
        let Some(target) = self
            .dictation
            .target
            .as_ref()
            .filter(|_| self.dictation.field == Field::Editor)
        else {
            return false;
        };
        match &self.dictation.side {
            Some(chat) => !chat
                .upgrade()
                .is_some_and(|chat| chat.read(cx).edit_input() == Some(target)),
            None => self.edit_input() != Some(target),
        }
    }

    /// The text field dictation writes into: `target`, or the composer.
    fn dictation_field(&self) -> Entity<TextareaState> {
        self.dictation
            .target
            .clone()
            .unwrap_or_else(|| self.composer.text.clone())
    }

    /// Start dictating into `target`, or into the composer when it is None.
    pub(super) fn start_dictation_into(
        &mut self,
        target: Option<Entity<TextareaState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_dictating(target, Field::Composer, window, cx);
    }

    /// Start dictating into `target` (the composer when None), which is `field`'s.
    pub(super) fn start_dictating(
        &mut self,
        target: Option<Entity<TextareaState>>,
        field: Field,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(account) = self.account_gateway() else { return };
        if let Some(mut handle) = self.dictation.handle.take() {
            handle.cancel();
        }
        // A side chat that dictated folds its pill away; `start_side_dictation` names the side chat again.
        self.notify_dictating_side(cx);
        self.dictation.side = None;
        self.dictation.target = target;
        self.dictation.field = field;
        let (value, cursor) = {
            let state = self.dictation_field().read(cx);
            (state.value().to_string(), state.cursor())
        };
        let cursor = cursor.min(value.len());
        self.overlay.close_mic_menu();
        let state = &mut self.dictation;
        state.link = None;
        state.id += 1;
        state.mic = Mic::Starting;
        state.before = value[..cursor].to_string();
        state.after = value[cursor..].to_string();
        state.last = value.clone();
        state.levels = VecDeque::from(vec![0.; BARS]);
        state.started = None;
        state.heard = false;
        // Remembered on this device only once the dictation listens (`on_dictation`).
        self.mic_note = state
            .privacy_note_due(crate::paths::dictation_notice_told)
            .then(|| PRIVACY.into());
        state.handle = account.dictate(state.id);
        if state.handle.is_none() {
            state.mic = Mic::Idle;
            return;
        }
        // The timer moves once a second; the window draws again for it.
        state._tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let Ok(busy) = this.update(cx, |this, cx| {
                    cx.notify();
                    this.notify_dictating_side(cx);
                    this.dictation.busy()
                }) else {
                    break;
                };
                if !busy {
                    break;
                }
            }
        }));
        match &self.dictation.target {
            Some(field) => field.update(cx, |field, cx| field.focus(window, cx)),
            None => self.focus_composer(window, cx),
        }
        cx.notify();
    }

    /// Stop listening and keep the last words. The button is back at once: the service's last words (up to a few
    /// seconds) land in the composer after it, unless the person typed in the meantime.
    pub(super) fn stop_dictation(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = &mut self.dictation.handle {
            handle.stop();
        }
        if self.dictation.busy() {
            self.dictation.mic = Mic::Idle;
            self.mic_note = None;
        }
        self.notify_dictating_side(cx);
        cx.notify();
    }

    /// End the session composer's dictation now, keeping what is already in the composer (on send, or a new chat). A
    /// side chat's dictation goes on: it ends with its own send (`end_side_dictation`).
    pub(super) fn cancel_dictation(&mut self) {
        if self.dictation.owned_by(None) {
            self.drop_dictation();
        }
    }

    /// End the session's dictation now, wherever it writes: the words already in place stay, late ones are dropped.
    fn drop_dictation(&mut self) {
        if let Some(mut handle) = self.dictation.handle.take() {
            handle.cancel();
        }
        if self.dictation.busy() {
            self.dictation.mic = Mic::Idle;
        }
        self.dictation.target = None;
        self.mic_note = None;
    }

    pub(super) fn on_dictation(&mut self, id: u64, event: DictationEvent, window: &mut Window, cx: &mut Context<Self>) {
        if id != self.dictation.id || self.dictation.handle.is_none() {
            return;
        }
        // An editor that closed without its Send or Cancel takes its dictation with it, so no words go out of sight.
        if self.dictating_editor_gone(cx) {
            match self.dictation.side.as_ref().map(|side| side.entity_id()) {
                Some(chat) => self.end_side_dictation(chat, cx),
                None => self.cancel_edit_dictation(),
            }
            cx.notify();
            return;
        }
        match event {
            // A stop while starting wins over the service's late hello.
            DictationEvent::Listening if self.dictation.mic == Mic::Starting => {
                self.dictation.mic = Mic::Listening;
                self.dictation.started = Some(Instant::now());
                // Voice streams from now, with the note up: it has been shown, so this device remembers it.
                if self.mic_note.as_ref().is_some_and(|note| note.as_ref() == PRIVACY)
                    && self.dictation.privacy_note_heard()
                {
                    crate::paths::mark_dictation_notice_told();
                }
            }
            DictationEvent::Listening => {}
            // The privacy note, when it is up, is the one that must be read; the fallback waits for the next time.
            DictationEvent::FellBack { wanted, using }
                if !self.mic_note.as_ref().is_some_and(|note| note.as_ref() == PRIVACY) =>
            {
                self.mic_note = Some(fell_back_note(&wanted, using.as_deref()).into());
                self.dictation.link = Some(NoteLink::Choose);
            }
            DictationEvent::FellBack { .. } => {}
            DictationEvent::Level(level) => {
                let levels = &mut self.dictation.levels;
                levels.pop_front();
                levels.push_back(level);
                // A dictation that listens and hears nothing says so, until the first sound.
                match self.dictation.hear(level, Instant::now()) {
                    Silence::Say => {
                        self.mic_note = Some(SILENT.into());
                        self.dictation.link = Some(NoteLink::Choose);
                    }
                    Silence::Broken if self.mic_note.as_ref().is_some_and(|note| note.as_ref() == SILENT) => {
                        self.mic_note = None;
                        self.dictation.link = None;
                    }
                    Silence::Broken | Silence::Same => {}
                }
            }
            DictationEvent::Text(words) => {
                // Stopped, and the person has typed since: the late words would overwrite them.
                let field = self.dictation_field();
                if !self.dictation.busy() && *field.read(cx).value() != *self.dictation.last {
                    return;
                }
                let text = compose(&self.dictation.before, &words, &self.dictation.after);
                // The caret sits after the words, before what followed it.
                let head = &text[..text.len() - self.dictation.after.len()];
                let line = head.matches('\n').count() as u32;
                let character = head.rsplit('\n').next().unwrap_or("").chars().count() as u32;
                field.update(cx, |state, cx| {
                    state.set_value(super::slash::mention::pills::content(&text), window, cx);
                    state.set_cursor_position(Position { line, character }, window, cx);
                });
                if self.dictation.target.is_none() {
                    self.composer
                        .edit(cx, |composer, _| composer.empty = text.trim().is_empty());
                }
                self.suggestion = None;
                self.dictation.last = text;
            }
            DictationEvent::Finishing => {}
            DictationEvent::Ended => {
                self.dictation.mic = Mic::Idle;
                self.dictation.handle = None;
                self.mic_note = None;
            }
            // After a stop, a failure only loses the last words: no need to say so.
            DictationEvent::Failed(_) if !self.dictation.busy() => self.dictation.handle = None,
            DictationEvent::Failed(problem) => {
                self.dictation.mic = Mic::Refused;
                self.dictation.handle = None;
                self.mic_note = Some(problem.message().into());
                self.dictation.link = problem_link(problem);
            }
        }
        self.notify_dictating_side(cx);
        cx.notify();
    }

    /// Open `field`'s microphone menu and read the system's microphones for it, off the UI thread.
    pub(super) fn open_mic_menu(&mut self, field: Field, cx: &mut Context<Self>) {
        if self.dictation.busy() {
            return;
        }
        self.close_side_mic_menu(cx);
        self.overlay.close_attach_menu();
        self.open_overlay(Overlay::MicMenu);
        self.dictation.menu_field = field;
        self.list_microphones(cx);
        cx.notify();
    }

    /// Read the system's microphones for an open menu, off the UI thread.
    pub(super) fn list_microphones(&mut self, cx: &mut Context<Self>) {
        self.dictation.microphones = None;
        let listing = cx.background_executor().spawn(async { crate::microphones::list() });
        self.dictation._listing = Some(cx.spawn(async move |this, cx| {
            let microphones = listing.await;
            let _ = this.update(cx, |this, cx| {
                this.dictation.microphones = Some(microphones);
                if let Some(chat) = this.dictation.side_menu.as_ref().and_then(WeakEntity::upgrade) {
                    chat.update(cx, |_, cx| cx.notify());
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn close_mic_menu(&mut self) {
        self.overlay.close_mic_menu();
        self.dictation._listing = None;
    }

    /// Use `choice` from now on (None: the system default), and save it on this computer.
    pub(super) fn choose_microphone(&mut self, choice: Option<Choice>, cx: &mut Context<Self>) {
        self.close_mic_menu();
        self.close_side_mic_menu(cx);
        if let Err(problem) = crate::paths::save_dictation_microphone(choice.as_ref()) {
            self.composer.pass_note(problem, cx);
        }
        self.dictation.choice = choice;
        // A note that asked for a microphone has its answer.
        if self.dictation.link == Some(NoteLink::Choose) {
            self.mic_note = None;
            self.dictation.link = None;
            if self.dictation.mic == Mic::Refused {
                self.dictation.mic = Mic::Idle;
            }
        }
        self.notify_dictating_side(cx);
        cx.notify();
    }

    pub(super) fn open_sound_settings(&mut self, cx: &mut Context<Self>) {
        self.close_mic_menu();
        self.close_side_mic_menu(cx);
        if !crate::microphones::open_sound_settings() {
            self.composer.pass_note("Nexus couldn't open the sound settings.", cx);
        }
        cx.notify();
    }

    /// Follow the dictation note's link. Choose opens the microphone menu of the field that shows the note.
    pub(super) fn follow_note_link(&mut self, link: NoteLink, cx: &mut Context<Self>) {
        let field = self.dictation.field;
        match link {
            NoteLink::Choose => match self.dictation.side.clone() {
                Some(chat) => self.open_side_mic_menu(chat, field, cx),
                None => self.open_mic_menu(field, cx),
            },
            NoteLink::Privacy => {
                if !crate::microphones::open_privacy_settings() {
                    self.composer.pass_note("Nexus couldn't open the system settings.", cx);
                }
                cx.notify();
            }
        }
    }

    /// The link at the end of dictation's note under the composer, while that note shows.
    pub(super) fn render_mic_note_link(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.composer_mic_note()?;
        self.mic_note_link("mic-note-link", palette, cx)
    }

    /// The link that follows dictation's note, when the note has one.
    fn mic_note_link(&self, id: &'static str, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let link = self.dictation.link?;
        Some(
            div()
                .id(id)
                .text_color(palette.foreground)
                .underline()
                .cursor_pointer()
                .child(link.label())
                .on_click(cx.listener(move |this, _, _, cx| this.follow_note_link(link, cx)))
                .into_any_element(),
        )
    }

    /// The session composer's mic (`mic_view.rs`). A side chat's dictation shows in the side chat, and the editor's in
    /// the editor, not here.
    pub(super) fn render_mic(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(reason) = self.account_control_reason() {
            return super::mic_view::disabled_mic(reason, palette);
        }
        let look = self.dictation.look(None, Field::Composer, self.overlay.mic_menu());
        let actions = super::mic_actions::composer_actions(cx.weak_entity());
        super::mic_view::render_mic(&look, &actions, palette, cx)
    }

    /// Dictation in the editor in a sent message's place, in the session or the open Gateway chat: its mic, writing
    /// into `input`, and dictation's note while the editor dictates.
    pub(super) fn render_edit_dictation(
        &self,
        input: &Entity<TextareaState>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> super::message_editor::Dictation {
        let mic = match self.account_control_reason() {
            Some(reason) => super::mic_view::disabled_mic(reason, palette),
            None => {
                let look = self.dictation.look(None, Field::Editor, self.overlay.mic_menu());
                let actions = super::mic_actions::edit_actions(cx.weak_entity(), input.clone());
                super::mic_view::render_mic(&look, &actions, palette, cx)
            }
        };
        let note = self
            .mic_note
            .clone()
            .filter(|_| self.dictation.owns(None, Field::Editor))
            .map(|note| {
                let link = self.mic_note_link("edit-mic-note-link", palette, cx);
                super::message_editor::note_line(note, link, palette)
            });
        super::message_editor::Dictation { mic, note }
    }
}
