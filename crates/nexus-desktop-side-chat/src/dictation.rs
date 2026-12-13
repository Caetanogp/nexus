//! Dictation in the side chat's composer and in its message editor, as the session's: the same mic, microphone menu,
//! listening pill and note (`mic_view.rs`). The words go into that field; the workspace keeps the one dictation
//! (`workspace.rs`).
use super::*;
use crate::palette::Palette;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use nexus_desktop_composer::message_editor;
use nexus_desktop_voice::mic::Field;
use nexus_desktop_voice::mic_view::{disabled_mic, render_mic};

impl SideChat {
    /// The mic in the composer's toolbar, before Stop and Send. None until a workspace shows this side chat.
    pub(super) fn render_dictation(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.render_mic_in(Field::Composer, self.input.clone(), p, cx)
    }

    /// Dictation in the editor in a message's place, writing into `input`: its mic before Esc, Cancel and Send, and
    /// dictation's note while the editor dictates. None until a workspace shows this side chat.
    pub(super) fn render_edit_dictation(
        &self,
        input: &Entity<TextareaState>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<message_editor::Dictation> {
        let mic = self.render_mic_in(Field::Editor, input.clone(), p, cx)?;
        let note = self
            .dictation_note(Field::Editor, p, cx)
            .map(|(note, link)| message_editor::note_line(note, link, p));
        Some(message_editor::Dictation { mic, note })
    }

    /// Esc in the editor: stop its dictation while it dictates, else cancel the edit. The workspace stops it from its
    /// subscription, after this update: stopping redraws this side chat, which can't be updated while it already is.
    pub fn editor_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        let dictating = self
            .host
            .as_ref()
            .is_some_and(|host| host.listening(me, Field::Editor, cx));
        match message_editor::escape(dictating) {
            message_editor::Escape::StopDictation => cx.emit(SideEvent::StopEditDictation),
            message_editor::Escape::Cancel => self.cancel_edit(window, cx),
        }
    }

    /// The mic of `field`, writing into `input`.
    fn render_mic_in(
        &self,
        field: Field,
        input: Entity<TextareaState>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let host = self.host.clone()?;
        let (look, disabled) = host.mic(cx.entity_id(), field, cx)?;
        if let Some(reason) = disabled {
            return Some(disabled_mic(reason, p));
        }
        let actions = host.mic_actions(cx.weak_entity(), field, input);
        Some(render_mic(&look, &actions, p, cx))
    }

    /// Dictation's note (the privacy line, a refused microphone) over the composer while the composer dictates, with
    /// its link.
    pub(super) fn render_dictation_note(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (note, link) = self.dictation_note(Field::Composer, p, cx)?;
        Some(
            h_flex()
                .px(px(4.))
                .gap(px(6.))
                .flex_wrap()
                .text_size(px(12.))
                .text_color(p.muted)
                .child(note)
                .children(link)
                .into_any_element(),
        )
    }

    /// Dictation's note while `field` dictates, and the link that follows it.
    fn dictation_note(
        &self,
        field: Field,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<(SharedString, Option<AnyElement>)> {
        let host = self.host.clone()?;
        let (note, link) = host.mic_note(cx.entity_id(), field, cx)?;
        let link = link.map(|link| {
            div()
                .id("side-mic-note-link")
                .text_color(p.foreground)
                .underline()
                .cursor_pointer()
                .child(link.label())
                .on_click(move |_, _, cx| {
                    host.follow_note_link(link, cx);
                })
                .into_any_element()
        });
        Some((note, link))
    }
}
