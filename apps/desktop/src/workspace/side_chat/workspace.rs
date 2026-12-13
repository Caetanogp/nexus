use super::*;
use crate::voice::mic::Field;

impl Workspace {
    pub(in crate::workspace) fn open_side_chat(&self) -> Option<Entity<SideChat>> {
        let View::Code(view) = &self.view else {
            return None;
        };
        self.side
            .side_chat_for
            .get(&view.id)
            .and_then(|id| self.side.side_chats.get(id))
            .map(|(chat, _)| chat.clone())
    }

    /// Whether files dropped on the window go to the side chat: it shows, so its composer takes them.
    pub(in crate::workspace) fn side_chat_takes_drop(&self) -> bool {
        self.side.side_chat_visible && self.open_side_chat().is_some()
    }

    /// Files dragged over the window, or not: the drop outline goes on the composer that takes them.
    pub(in crate::workspace) fn show_file_drag(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.file_drag != on {
            self.file_drag = on;
            cx.notify();
        }
        let side = on && self.side_chat_takes_drop();
        if let Some(chat) = self.open_side_chat() {
            chat.update(cx, |chat, cx| chat.show_file_drag(side, cx));
        }
    }

    pub(in crate::workspace) fn waiting_side_chat(&self) -> Option<&super::RetainedChat> {
        let View::Code(view) = &self.view else { return None };
        self.side
            .side_chat_for
            .get(&view.id)
            .and_then(|id| self.side.side_chat_waiting.get(id))
    }
    pub(in crate::workspace) fn sync_side_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.adopt_side_chats(window, cx);
        // Opening it reads it: its entry stops saying "Finished, unread" now, not at the sessions' next read.
        self.note_side_chat_seen(cx);
        let current = match &self.view {
            View::Code(view) if self.side.open && self.side.side_chat_visible => {
                self.side.side_chat_for.get(&view.id).map(String::as_str)
            }
            _ => None,
        };
        let palette = crate::palette::Palette::for_choice(self.theme, window.appearance());
        let files = self.file_chips(palette, cx);
        for (id, (chat, _)) in &self.side.side_chats {
            let files = files.clone().filter(|_| current == Some(id.as_str()));
            chat.update(cx, |chat, cx| {
                chat.set_files(files);
                chat.gateway_models(&self.models);
                chat.active(current == Some(id.as_str()), window, cx)
            });
        }
        // A side chat bound since the budget was read gets its line too (`budget.rs`).
        self.push_side_budget(cx);
    }

    pub(in crate::workspace) fn show_side_chat(
        &mut self,
        side: ThreadSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let View::Code(view) = &self.view else {
            return;
        };
        if side.source_thread_id.as_deref() != Some(view.id.as_str()) || !side.side_chat {
            return;
        }
        self.side.connection = None;
        let parent = view.id.clone();
        let Some(runs) = self.side_chat_runs(&parent) else {
            return;
        };
        if let Some((old, _)) = self.side.side_chats.get(&side.id)
            && old.read(cx).summary().id == side.id
        {
            self.side.side_chat_for.insert(parent, side.id.clone());
            self.side.side_chat_visible = true;
            self.side.open = true;
            old.update(cx, |chat, cx| {
                chat.active(true, window, cx);
                chat.input().focus_handle(cx).focus(window, cx);
            });
            cx.notify();
            return;
        }
        let side_id = side.id.clone();
        let parent_title = self
            .code_session()
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "Parent session".into());
        let chat = cx.new(|cx| SideChat::new(side, parent_title, runs, window, cx));
        self.bind_side_chat(parent.clone(), side_id.clone(), chat.clone(), window, cx);
        self.side.side_chat_for.insert(parent, side_id.clone());
        self.side.side_chat_visible = true;
        self.side.open = true;
        chat.update(cx, |chat, cx| {
            chat.active(true, window, cx);
            chat.input().update(cx, |i, cx| i.focus(window, cx));
        });
        cx.notify();
    }
    pub(super) fn bind_side_chat(
        &mut self,
        parent: String,
        side_id: String,
        chat: Entity<SideChat>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let guard = self.side_chat_guard(cx);
        let workspace = cx.weak_entity();
        chat.update(cx, |chat, _| {
            chat.authority(guard);
            chat.bind_host(std::rc::Rc::new(host::WindowHost(workspace)));
        });
        let closing = side_id.clone();
        let subscription = cx.subscribe_in(&chat, window, move |this, chat, event: &SideEvent, window, cx| {
            // A side chat that closes takes its dictation with it.
            if matches!(event, SideEvent::EndDictation | SideEvent::Closed(_)) {
                this.end_side_dictation(chat.entity_id(), cx);
            }
            let deleted = match event {
                SideEvent::EndDictation => return,
                SideEvent::EndEditDictation => {
                    if this.dictation.owns(Some(chat.entity_id()), Field::Editor) {
                        this.end_side_dictation(chat.entity_id(), cx);
                    }
                    return;
                }
                SideEvent::StopEditDictation => {
                    if this.dictation.listening_in(Some(chat.entity_id()), Field::Editor) {
                        this.stop_dictation(cx);
                    }
                    return;
                }
                SideEvent::QuietDictation => {
                    this.quiet_side_dictation(chat.entity_id(), cx);
                    return;
                }
                SideEvent::Closed(deleted) => deleted,
                SideEvent::Slash(action) => {
                    this.run_slash_action(*action, window, cx);
                    return;
                }
                // The window's image viewer, as the session composer's chips open it (`image_viewer.rs`).
                SideEvent::OpenImages(images, index) => {
                    this.open_image(images, *index, cx);
                    return;
                }
            };
            if let View::Code(view) = &this.view
                && this.side.side_chat_for.get(&view.id) == Some(&closing)
            {
                this.side.side_chat_visible = false;
                this.side.side_chat_for.remove(&view.id);
                this.restore_agents_after_side_chat(window, cx);
            }
            this.side.side_chat_for.retain(|_, side| side != &closing);
            if *deleted {
                if let Some((chat, _)) = this.side.side_chats.remove(&closing) {
                    chat.update(cx, |chat, _| chat.retire(true));
                }
            }
            cx.notify();
        });

        self.side.side_chat_for.insert(parent, side_id.clone());
        self.side.side_chats.insert(side_id, (chat, subscription));
    }
}

impl Workspace {
    /// Draw the side chat that dictates again: its pill, timer and note follow the dictation.
    pub(in crate::workspace) fn notify_dictating_side(&self, cx: &mut Context<Self>) {
        if let Some(chat) = self.dictation.side.as_ref().and_then(WeakEntity::upgrade) {
            chat.update(cx, |_, cx| cx.notify());
        }
    }

    /// Dictation's note for the session composer: none while a side chat or a message's editor dictates, as it shows
    /// there.
    pub(in crate::workspace) fn composer_mic_note(&self) -> Option<SharedString> {
        self.mic_note
            .clone()
            .filter(|_| self.dictation.owns(None, Field::Composer))
    }

    /// Dictation's note and its link for `field` in the side chat `chat`, while the dictation is its.
    pub(in crate::workspace) fn side_mic_note(
        &self,
        chat: EntityId,
        field: Field,
    ) -> Option<(SharedString, Option<crate::voice::mic::NoteLink>)> {
        let note = self
            .mic_note
            .clone()
            .filter(|_| self.dictation.owns(Some(chat), field))?;
        Some((note, self.dictation.link))
    }

    /// The side chat's mic in `field`: stop its dictation, or start one into `input` (another field's ends first).
    pub(in crate::workspace) fn toggle_side_dictation(
        &mut self,
        chat: WeakEntity<SideChat>,
        field: Field,
        input: Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dictation.listening_in(Some(chat.entity_id()), field) {
            self.stop_dictation(cx);
            return;
        }
        self.close_side_mic_menu(cx);
        self.start_dictating(Some(input), field, window, cx);
        self.dictation.side = Some(chat);
        self.notify_dictating_side(cx);
    }

    /// The side chat `chat` opened a message's editor: its composer goes quiet, so the composer's dictation stops. Its
    /// words stay, and the last ones still land there.
    pub(in crate::workspace) fn quiet_side_dictation(&mut self, chat: EntityId, cx: &mut Context<Self>) {
        if self.dictation.listening_in(Some(chat), Field::Composer) {
            self.stop_dictation(cx);
        }
    }

    /// The side chat `chat` sent or closed: its dictation ends, keeping what is already in its composer.
    pub(in crate::workspace) fn end_side_dictation(&mut self, chat: EntityId, cx: &mut Context<Self>) {
        if self.dictation.side_menu_open(chat) {
            self.close_side_mic_menu(cx);
        }
        if !self.dictation.owned_by(Some(chat)) {
            return;
        }
        if let Some(mut handle) = self.dictation.handle.take() {
            handle.cancel();
        }
        if self.dictation.busy() {
            self.dictation.mic = crate::voice::mic::Mic::Idle;
        }
        self.mic_note = None;
        self.notify_dictating_side(cx);
        self.dictation.side = None;
        self.dictation.target = None;
        cx.notify();
    }

    /// Open the microphone menu of `field` in the side chat `chat`, and read the microphones for it.
    pub(in crate::workspace) fn open_side_mic_menu(
        &mut self,
        chat: WeakEntity<SideChat>,
        field: Field,
        cx: &mut Context<Self>,
    ) {
        if self.dictation.busy() {
            return;
        }
        self.close_mic_menu();
        self.close_side_mic_menu(cx);
        if let Some(entity) = chat.upgrade() {
            entity.update(cx, |_, cx| cx.notify());
        }
        self.dictation.side_menu = Some(chat);
        self.dictation.menu_field = field;
        self.list_microphones(cx);
        cx.notify();
    }

    pub(in crate::workspace) fn close_side_mic_menu(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.dictation.side_menu.take() else {
            return;
        };
        self.dictation._listing = None;
        if let Some(chat) = chat.upgrade() {
            chat.update(cx, |_, cx| cx.notify());
        }
    }
}
