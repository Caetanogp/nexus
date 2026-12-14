//! Rewind and Edit on a person's message in the open Gateway chat, as the Nexus app's (`editable-prompt.tsx`,
//! `session-view.tsx`'s `rewindMessage`). Rewind asks first, then puts the message back in the composer; Edit opens in
//! the message's place with its attachments as chips the person can remove or add to, and Send rewinds, then sends the
//! new text with the editor's attachments (the stored ones as they are while they had not loaded). A rewound message
//! and the later ones stay, dimmed. The rule is `nexus_desktop_core::chat_rewind`; the calls are
//! `Gateway::rewind`'s.

use crate::workspace::glass::FloatingGround;
use std::sync::Arc;

use super::mic::Field;
use super::{message_editor, message_versions};
use crate::model::Role;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::chat_rewind::{self, RestoredFile, RestoredPrompt};

use super::transcript::Entry;
use super::{Workspace, glyph};
use crate::attachments::{self, Incoming, Source};
use crate::gateway::OpenedChat;
use crate::palette::Palette;

/// How much a rewound message fades (`.chat-message-rewound`).
pub(super) const REWOUND_OPACITY: f32 = 0.45;

/// Rewind's confirmation or the editor, open on one message.
pub(super) struct ChatRewind {
    /// The entry it is open on.
    pub entry: usize,
    /// The editor in the message's place; `None` is Rewind's confirmation under it.
    pub editor: Option<(Entity<TextareaState>, Subscription)>,
    /// The editor's attachments, once the message's own have loaded (`chat_attachments.rs`). `None` while they have
    /// not: the message's stored attachments then go along as they are, and the editor says so.
    pub attachments: Option<message_editor::EditAttachments>,
    pub busy: bool,
    pub error: Option<SharedString>,
    /// The rewind sent, so a late answer restores its prompt without changing another editor.
    pub ask: u64,
}

/// What Rewind and editing a sent message hold for the chat that is open.
#[derive(Default)]
pub(super) struct ChatEdits {
    /// Rewind's confirmation or the editor, open on one of the person's messages, the last rewind sent.
    pub(super) rewind: Option<ChatRewind>,
    pub(super) rewind_ask: u64,
    pub(super) rewind_edit: AfterRewind,
    pub(super) edit_sent: Option<EditSent>,
    /// The edited messages' versions and which one shows (`message_versions.rs`): ‹ 2 / 2 › on the question. Its
    /// rows follow the open chat's entries; a choice in a chat no longer open is forgotten, as its entries' ids go.
    pub(super) versions: super::message_versions::Versions,
}

/// What the rewind under way does once Gateway answers.
#[derive(Default)]
pub(super) enum AfterRewind {
    /// Rewind: the message goes back to the composer.
    #[default]
    PutBack,
    /// Edit: the new text goes with the message's stored attachments, as they are.
    Send,
    /// Edit: the new text goes with the editor's attachments.
    SendWith(attachments::Draft),
}

/// The editor's attachments as they go: a referenced artifact whose source the message stored as a data file gets it
/// back from the rewind's `prompt`, so the chat reads the same source again (`attachments::chat_body`).
pub(super) fn with_artifact_sources(mut draft: attachments::Draft, prompt: &RestoredPrompt) -> attachments::Draft {
    for file in &mut draft.files {
        let Some(reference) = file.artifact.as_ref().filter(|_| file.bytes.is_empty()) else {
            continue;
        };
        let name = reference.source_file();
        if let Some(source) = prompt.files.iter().find(|stored| stored.name == name) {
            file.bytes = Arc::new(source.bytes.clone());
        }
    }
    draft
}

/// Where the open chat holds the attachments of the message being edited ([`message_editor::Slot`]).
pub(super) fn edit_attachments(this: &mut Workspace) -> Option<&mut message_editor::EditAttachments> {
    this.chat_edits
        .rewind
        .as_mut()
        .filter(|open| open.editor.is_some())?
        .attachments
        .as_mut()
}

/// A question an edit sent, until Gateway stores it: a send that fails before then gives the prompt back
/// (`session-view.tsx`: `if (!accepted) restorePrompt(prompt)`).
#[derive(Clone)]
pub(super) struct EditSent {
    pub turn: u64,
    pub text: String,
    pub draft: attachments::Draft,
}

/// The files a rewind gave back, as the composer takes files from outside (`attachments::prepare`).
pub(super) fn incoming(prompt: &RestoredPrompt) -> Vec<Incoming> {
    let file = |file: &RestoredFile, image: bool| Incoming {
        name: file.name.clone(),
        media_type: image.then(|| file.media_type.clone()),
        size: file.bytes.len() as u64,
        source: Source::Bytes(Arc::new(file.bytes.clone())),
    };
    prompt
        .images
        .iter()
        .map(|image| file(image, true))
        .chain(prompt.files.iter().map(|data| file(data, false)))
        .collect()
}

impl Workspace {
    /// Whether an answer or a rewind runs, so Rewind and Edit wait (`session-view.tsx`'s `busy`).
    pub(super) fn chat_busy(&self) -> bool {
        self.chat_turns.asking.is_some() || self.chat_edits.rewind.as_ref().is_some_and(|open| open.busy)
    }

    fn entry_of<'a>(&self, entry: usize, cx: &'a App) -> Option<&'a Entry> {
        self.open_chat
            .entries(cx)
            .iter()
            .find(|candidate| candidate.id == entry)
    }

    /// Ask to rewind to before entry `entry`: its confirmation opens under it.
    pub(super) fn ask_chat_rewind(&mut self, entry: usize, cx: &mut Context<Self>) {
        if self.chat_busy() {
            return;
        }
        // Rewind's confirmation takes an open editor's place, and its dictation with it.
        self.cancel_edit_dictation();
        self.chat_edits.rewind = Some(ChatRewind {
            entry,
            editor: None,
            attachments: None,
            busy: false,
            error: None,
            ask: self.chat_edits.rewind_ask,
        });
        cx.notify();
    }

    /// Close the confirmation or the editor, unless its rewind is under way.
    pub(super) fn cancel_chat_rewind(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_edits.rewind.as_ref().is_some_and(|open| !open.busy) {
            let editing = self.chat_edits.rewind.take().is_some_and(|open| open.editor.is_some());
            if editing {
                self.cancel_edit_dictation();
                self.focus_composer(window, cx);
            }
            cx.notify();
        }
    }

    /// Edit entry `entry` in place: its text goes in an editor where the message was.
    pub(super) fn start_chat_edit(&mut self, entry: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_busy() {
            return;
        }
        let Some((text, attachments)) = self.entry_of(entry, cx).map(|entry| {
            let loaded = entry.attachment_load.ready();
            let attachments = loaded
                .then(|| message_editor::EditAttachments::new(entry.attachments.clone(), attachments::Target::Chat));
            (entry.text.to_string(), attachments)
        }) else {
            return;
        };
        let input = cx.new(|cx| TextareaState::new(window, cx).submit_on_enter(true).auto_grow(3, 12));
        input.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.focus(window, cx);
        });
        // Enter sends and Shift+Enter is a new line, as in the composer.
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                this.send_chat_edit(window, cx);
            }
        });
        self.chat_edits.rewind = Some(ChatRewind {
            entry,
            editor: Some((input, subscription)),
            attachments,
            busy: false,
            error: None,
            ask: self.chat_edits.rewind_ask,
        });
        // A dictation that writes into an earlier editor goes with it, and the quiet composer's stops.
        self.cancel_edit_dictation();
        self.quiet_composer_dictation(cx);
        cx.notify();
    }

    /// Entry `entry`'s attachments finished loading: an editor open on it that still waited for them shows them as its
    /// chips. One already sending keeps what it sends.
    pub(super) fn chat_edit_loaded(&mut self, entry: usize, loaded: attachments::Draft) {
        if let Some(open) = self
            .chat_edits
            .rewind
            .as_mut()
            .filter(|open| open.entry == entry && open.editor.is_some() && !open.busy && open.attachments.is_none())
        {
            open.attachments = Some(message_editor::EditAttachments::new(loaded, attachments::Target::Chat));
        }
    }

    /// Rewind's Rewind: the message goes back to the composer.
    pub(super) fn confirm_chat_rewind(&mut self, cx: &mut Context<Self>) {
        self.start_rewind(None, cx);
    }

    /// The editor's Send: rewind, then send the edited text with the editor's attachments.
    pub(super) fn send_chat_edit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self
            .chat_edits
            .rewind
            .as_ref()
            .and_then(|open| open.editor.as_ref())
            .map(|(input, _)| input.read(cx).value().to_string())
        else {
            return;
        };
        self.start_rewind(Some(text), cx);
    }

    /// Send the rewind open now: `edit` is the editor's text, `None` for Rewind.
    fn start_rewind(&mut self, edit: Option<String>, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        let busy = self.chat_busy();
        let Some(open) = self.chat_edits.rewind.as_ref().filter(|open| !open.busy) else {
            return;
        };
        let entry = open.entry;
        if busy {
            if let Some(open) = &mut self.chat_edits.rewind {
                open.error = Some(chat_rewind::BUSY.into());
            }
            cx.notify();
            return;
        }
        let Some((message, text, refs)) = self.entry_of(entry, cx).and_then(|entry| {
            Some((
                entry.stored.id.clone()?,
                entry.text.to_string(),
                entry.stored.attachments.clone(),
            ))
        }) else {
            return;
        };
        let Some(session) = self.open_chat.head(cx).id().map(String::from) else {
            return;
        };
        // An edit whose attachments loaded sends the editor's list; one whose did not, the stored ones as they are.
        let held = self
            .chat_edits
            .rewind
            .as_ref()
            .and_then(|open| open.attachments.as_ref());
        let after = match (&edit, held) {
            (None, _) => AfterRewind::PutBack,
            (Some(edit), Some(held)) if message_editor::can_send(edit, held.count(), held.attaching, false) => {
                AfterRewind::SendWith(held.draft.clone())
            }
            (Some(edit), None) if chat_rewind::can_send_edit(edit, refs.len(), false) => AfterRewind::Send,
            (Some(_), _) => return,
        };
        self.chat_open.read.mutated(Some(&session));
        self.chat_open.kept.mutated();
        self.chat_edits.rewind_ask += 1;
        let ask = self.chat_edits.rewind_ask;
        if let Some(open) = &mut self.chat_edits.rewind {
            open.busy = true;
            open.error = None;
            open.ask = ask;
        }
        // Send ends the editor's dictation first: the words in the field go, and none land after.
        if edit.is_some() {
            self.cancel_edit_dictation();
        }
        self.chat_edits.rewind_edit = after;
        // Every stored attachment is read even for an edit that removed some: the rewind cuts nothing it cannot give
        // back, and an artifact's stored source comes back to go with it (`with_artifact_sources`).
        let attachments = refs.into_iter().map(|attachment| attachment.id).collect();
        account_gateway.rewind(ask, session, message, edit.unwrap_or(text), attachments);
        cx.notify();
    }

    /// Gateway answered rewind `ask`: on success the chat shows as Gateway keeps it now, and the prompt goes back to
    /// the composer (Rewind) or is sent (Edit). A failure keeps the confirmation or the editor open, with why.
    pub(super) fn chat_rewound(
        &mut self,
        ask: u64,
        outcome: Result<(OpenedChat, RestoredPrompt), (String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        let active = self
            .chat_edits
            .rewind
            .as_ref()
            .is_some_and(|open| open.ask == ask && open.busy);
        let (chat, prompt) = match outcome {
            Ok(done) => done,
            Err((error, text)) => {
                if active && let Some(open) = &mut self.chat_edits.rewind {
                    open.busy = false;
                    open.error = Some(error.into());
                } else {
                    self.put_back_prompt(&text, attachments::Draft::default(), window, cx);
                    self.composer.edit(cx, |composer, _| composer.note = Some(error.into()));
                }
                return;
            }
        };
        let session = chat.id;
        let same_chat = active && self.open_chat.head(cx).is(&session);
        let after = if active {
            self.chat_edits.rewind = None;
            std::mem::take(&mut self.chat_edits.rewind_edit)
        } else {
            AfterRewind::PutBack
        };
        let edit = matches!(after, AfterRewind::Send) && same_chat;
        if same_chat {
            let entries = self.entries_from(chat.messages, cx);
            self.open_chat.set_entries(entries, cx);
            self.notice = None;
            self.suggestion = None;
            self.close_page(window, cx);
        }
        account_gateway.list_sessions();
        // The editor's attachments are ready: they go as they are, or back to the composer if the chat changed.
        if let AfterRewind::SendWith(draft) = after {
            let draft = with_artifact_sources(draft, &prompt);
            self.give_back(same_chat, prompt.text, draft, None, window, cx);
            return;
        }
        let files = incoming(&prompt);
        if files.is_empty() {
            self.give_back(edit, prompt.text, attachments::Draft::default(), None, window, cx);
            return;
        }
        // The images' thumbnails are made off the UI thread, as an attach's.
        self.composer.edit(cx, |composer, _| composer.attaching += 1);
        cx.spawn_in(window, async move |this, cx| {
            let prepared = cx
                .background_executor()
                .spawn(async move { attachments::prepare(files) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.composer.edit(cx, |composer, _| composer.attaching -= 1);
                let mut draft = attachments::Draft::default();
                let problem = attachments::merge(&mut draft, prepared);
                // The person can leave while thumbnails are prepared too. Restore instead of sending elsewhere.
                let edit = edit && this.open_chat.head(cx).is(&session);
                this.give_back(edit, prompt.text, draft, problem, window, cx);
            });
        })
        .detach();
    }

    /// After a rewind: send the edit, or put the prompt back in the composer.
    pub(super) fn give_back(
        &mut self,
        edit: bool,
        text: String,
        draft: attachments::Draft,
        problem: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut rejected = false;
        if edit {
            let refused = self.gateway_payload_submission(&text, &draft);
            if self.chat_turns.asking.is_none()
                && self.ensure_gateway_execution(cx)
                && self.try_ask(text.clone(), draft.clone(), cx)
            {
                self.chat_edits.edit_sent = Some(EditSent {
                    turn: self.chat_turns.turn,
                    text,
                    draft,
                });
                self.commit_gateway_queues(cx);
                self.focus_composer(window, cx);
            } else {
                self.draft_refused(refused, window, cx);
                rejected = true;
            }
        } else {
            self.put_back_prompt(&text, draft, window, cx);
        }
        self.composer.set_note(
            if rejected {
                Some("This message wasn't sent. Its draft was kept in the original account.".into())
            } else {
                problem.map(Into::into)
            },
            cx,
        );
        cx.notify();
    }

    /// Put a prompt back in the composer, under what is typed, its attachments after the ones attached
    /// (`mergeRestoredPrompt`).
    pub(super) fn put_back_prompt(
        &mut self,
        text: &str,
        draft: attachments::Draft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let problem = attachments::merge(
            &mut self.draft,
            attachments::Prepared {
                images: draft.images,
                files: draft.files,
                ..Default::default()
            },
        );
        self.put_back(text, window, cx);
        if problem.is_some() {
            self.composer
                .edit(cx, |composer, _| composer.note = problem.map(Into::into));
        }
    }

    /// An edit's question that Gateway never stored (failed or stopped first) goes back to the composer.
    pub(super) fn edit_not_sent(&mut self, turn: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sent) = self.chat_edits.edit_sent.take_if(|sent| sent.turn == turn) {
            self.put_back_prompt(&sent.text, sent.draft, window, cx);
        }
    }

    /// Rewind and Edit beside a question's Copy (`editable-prompt.tsx`), while it is stored, not rewound and not being
    /// edited. They show, dimmed, while an answer or a rewind runs.
    pub(super) fn render_prompt_actions(
        &self,
        entry: &Entry,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let editing = self
            .chat_edits
            .rewind
            .as_ref()
            .is_some_and(|open| open.entry == entry.id && open.editor.is_some());
        if entry.stored.id.is_none() || entry.stored.rewound || editing {
            return None;
        }
        let enabled = chat_rewind::can_act(true, false, self.chat_busy());
        let id = entry.id;
        let action = |name: &'static str, icon: Lucide, tip: &'static str| {
            div()
                .id((name, id))
                .size(px(28.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .child(glyph(icon, palette.faint))
                .map(|button| {
                    if enabled {
                        button
                            .cursor_pointer()
                            .hover(|style| style.bg(palette.hover))
                            .active(|style| style.opacity(0.7))
                    } else {
                        button.opacity(0.4)
                    }
                })
        };
        let rewind = action("prompt-rewind", Lucide::RotateCcw, "Rewind to this message").when(enabled, |button| {
            button.on_click(cx.listener(move |this, _, _, cx| this.ask_chat_rewind(id, cx)))
        });
        let edit = action("prompt-edit", Lucide::Pencil, "Edit this message").when(enabled, |button| {
            button.on_click(cx.listener(move |this, _, window, cx| this.start_chat_edit(id, window, cx)))
        });
        Some(h_flex().gap(px(2.)).child(rewind).child(edit))
    }

    /// The editor in a question's place, when it is open on `entry`, as a session's (`message_editor.rs`): the
    /// composer's field, the message's attachments as chips (or, until they load, the line that says they stay), then
    /// the + that attaches, Esc, Cancel and Send, and under it the line that says what Send replaces. Esc cancels.
    /// The editor open on sent question `entry`, in the transcript's draw. `entries` are the chat's, as that draw holds
    /// them: reading `open_chat.entries(cx)` here would panic.
    pub(super) fn render_prompt_editor(
        &self,
        entry: &Entry,
        entries: &[Entry],
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let open = self.chat_edits.rewind.as_ref().filter(|open| open.entry == entry.id)?;
        let (input, _) = open.editor.as_ref()?;
        let busy = open.busy;
        let text = input.read(cx).value();
        let sendable = match &open.attachments {
            Some(held) => message_editor::can_send(&text, held.count(), held.attaching, busy),
            None => chat_rewind::can_send_edit(&text, entry.stored.attachments.len(), busy),
        };
        let cancel = super::code_dock::answer_button("chat-edit-cancel", "Cancel", false, !busy, palette)
            .on_click(cx.listener(|this, _, window, cx| this.cancel_chat_rewind(window, cx)));
        let send = super::code_dock::answer_button(
            "chat-edit-send",
            // A Gateway chat's answer is not stopped from the editor: Edit waits for it (`chat_busy`).
            message_editor::send_label(
                if busy {
                    message_editor::Phase::Sending
                } else {
                    message_editor::Phase::Open
                },
                false,
                open.error.is_some(),
            ),
            true,
            sendable,
            palette,
        )
        .when(sendable, |button| {
            button
                .child(message_editor::enter_hint(palette))
                .on_click(cx.listener(|this, _, window, cx| this.send_chat_edit(window, cx)))
        });
        // The message's attachments as chips once they loaded; until then, the line that says they stay.
        let (parts, note) = match &open.attachments {
            Some(held) => (Some(held.parts(edit_attachments, palette, cx)), None),
            None => (
                None,
                chat_rewind::attachments_note(&entry.stored.attachments).map(Into::into),
            ),
        };
        let dictation = self.render_edit_dictation(input, palette, cx);
        let editor = message_editor::render(
            input,
            parts,
            note,
            open.error.clone(),
            Some(dictation),
            false,
            cancel,
            send,
            palette,
        )
        // Esc stops the editor's dictation, then leaves the editor.
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key != "escape" {
                return;
            }
            cx.stop_propagation();
            match message_editor::escape(this.dictation.listening_in(None, Field::Editor)) {
                message_editor::Escape::StopDictation => this.stop_dictation(cx),
                message_editor::Escape::Cancel => this.cancel_chat_rewind(window, cx),
            }
        }));
        let replies = entries
            .iter()
            .filter(|later| later.id > entry.id && matches!(later.role, Role::Assistant))
            .count();
        Some(
            v_flex()
                .w_full()
                .items_end()
                .gap(px(8.))
                .child(editor)
                .child(message_editor::replaced_line(replies, palette)),
        )
    }

    /// Lay the open chat's message versions out again for its entries, as they are now (`message_versions.rs`).
    pub(super) fn relayout_chat_versions(&mut self, cx: &App) {
        let entries = self.open_chat.entries(cx);
        let versions = &mut self.chat_edits.versions;
        versions.set_groups(message_versions::chat_groups(
            entries
                .iter()
                .map(|entry| (entry.id as i64, entry.role == Role::User, entry.stored.rewound)),
        ));
        let questions: Vec<(i64, usize)> = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.role == Role::User)
            .map(|(ix, entry)| (entry.id as i64, ix))
            .collect();
        versions.relayout_messages(entries.len(), &questions);
    }

    /// Show version `entry` of the question whose first version is entry `key`, or its latest (None), and scroll to
    /// it. The list measures the entries whose look changed on the next draw (`ChatList::sync_open`).
    pub(super) fn show_chat_version(&mut self, key: i64, entry: Option<i64>, cx: &mut Context<Self>) {
        match entry {
            Some(entry) => self.chat_edits.versions.show(key, entry),
            None => self.chat_edits.versions.back(key),
        }
        self.relayout_chat_versions(cx);
        if let Some(row) = self.chat_edits.versions.shown_row(key) {
            self.chat_list.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
        }
        cx.notify();
    }

    /// ‹ 2 / 2 › under an edited question, and under an earlier version the note with "Back to latest".
    pub(super) fn render_chat_versions(
        &self,
        entry: &Entry,
        version: message_versions::Row,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> (Option<Div>, Option<Div>) {
        let Some(switch) = version.switch else {
            return (None, None);
        };
        let id = entry.id as i64;
        let pick = |to: Option<i64>| -> message_versions::Pick {
            Box::new(cx.listener(move |this, _, _, cx| this.show_chat_version(switch.key, to, cx)))
        };
        let switcher = message_versions::switcher("chat", id, switch, palette, |to| pick(Some(to)));
        let note = version
            .earlier
            .then(|| message_versions::earlier_note("chat-version-back", id, switch, palette, pick(None)));
        (Some(switcher), note)
    }

    /// Whether entry `id` comes after the message being edited: Send replaces it, so it dims.
    pub(super) fn replaced_by_edit(&self, id: usize) -> bool {
        self.chat_edits
            .rewind
            .as_ref()
            .is_some_and(|open| open.editor.is_some() && id > open.entry)
    }

    /// Whether a message is being edited: the composer then goes quiet.
    pub(super) fn chat_editing(&self) -> bool {
        self.chat_edits
            .rewind
            .as_ref()
            .is_some_and(|open| open.editor.is_some())
    }

    /// Rewind's confirmation under a question, when it is open on `entry`: what it does and leaves, then Cancel and
    /// Rewind.
    pub(super) fn render_rewind_confirm(
        &self,
        entry: &Entry,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let open = self
            .chat_edits
            .rewind
            .as_ref()
            .filter(|open| open.entry == entry.id && open.editor.is_none())?;
        let busy = open.busy;
        Some(
            v_flex()
                .w(px(320.))
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(12.))
                .floating_ground(12., palette.pop, false, &palette)
                .shadow_md()
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .child("Rewind to before this message?"),
                )
                .child(note(chat_rewind::REWIND_NOTE, palette.muted))
                .children(open.error.clone().map(|error| note(error, palette.destructive)))
                .child(
                    h_flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            super::code_dock::answer_button("chat-rewind-cancel", "Cancel", false, !busy, palette)
                                .on_click(cx.listener(|this, _, window, cx| this.cancel_chat_rewind(window, cx))),
                        )
                        .child(
                            super::code_dock::answer_button(
                                "chat-rewind-confirm",
                                if busy { "Rewinding…" } else { "Rewind" },
                                true,
                                !busy,
                                palette,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.confirm_chat_rewind(cx))),
                        ),
                ),
        )
    }
}

fn note(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .text_size(px(12.5))
        .line_height(px(18.))
        .text_color(color)
        .child(text.into())
}

#[cfg(test)]
mod tests {
    use super::incoming;
    use crate::attachments::Source;
    use nexus_desktop_core::chat_rewind::{RestoredFile, RestoredPrompt};

    /// A rewind's files reach the composer as an attach's would: images by their type, data files by their name.
    #[test]
    fn a_rewinds_files_go_back_as_attached_files() {
        let file = |name: &str, media_type: &str| RestoredFile {
            name: name.into(),
            media_type: media_type.into(),
            bytes: b"abc".to_vec(),
        };
        let prompt = RestoredPrompt {
            text: "Original".into(),
            images: vec![file("picture.png", "image/png")],
            files: vec![file("notes.csv", "text/csv")],
        };
        let files = incoming(&prompt);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].media_type.as_deref(), Some("image/png"));
        assert_eq!(files[1].media_type, None);
        assert_eq!(files[1].name, "notes.csv");
        assert_eq!(files[1].size, 3);
        assert!(matches!(&files[1].source, Source::Bytes(bytes) if bytes.as_slice() == b"abc"));
    }

    /// An edit that keeps a referenced artifact sends the source the message stored for it; one with bytes of its own,
    /// or with no stored source, goes as it is.
    #[test]
    fn a_kept_artifact_gets_its_stored_source_back() {
        use crate::artifact_refs::{ArtifactRef, Target};
        use crate::attachments::{Attachment, Draft};
        use std::sync::Arc;
        let reference = |title: &str| {
            Some(Arc::new(ArtifactRef {
                title: title.into(),
                kind: "Doc".into(),
                target: Target::Page(format!("pag_{title}")),
                version: None,
                link: None,
            }))
        };
        let file = |id: u64, artifact: Option<Arc<ArtifactRef>>, bytes: &[u8]| Attachment {
            artifact,
            id,
            name: format!("file-{id}"),
            bytes: Arc::new(bytes.to_vec()),
            media_type: None,
            thumbnail: None,
        };
        let kept = reference("Plan");
        let source = kept
            .as_ref()
            .map(|reference| reference.source_file())
            .unwrap_or_default();
        let prompt = RestoredPrompt {
            text: "Original".into(),
            images: vec![],
            files: vec![RestoredFile {
                name: source,
                media_type: "text/markdown".into(),
                bytes: b"# Plan".to_vec(),
            }],
        };
        let draft = Draft {
            files: vec![
                file(1, kept, b""),
                file(2, reference("Other"), b""),
                file(3, None, b"data"),
            ],
            ..Draft::default()
        };
        let sent = super::with_artifact_sources(draft, &prompt);
        assert_eq!(sent.files[0].bytes.as_slice(), b"# Plan");
        assert!(sent.files[1].bytes.is_empty(), "no stored source to give back");
        assert_eq!(sent.files[2].bytes.as_slice(), b"data");
    }
}
