//! Rewriting a queued message in the composer (design page "Edit a queued message in the composer"). The pencil on an
//! "On queue" row moves the message into the composer: its words, and its files as the composer's own chips. The row
//! stays in its place and says "Editing". The other rows rest, dimmed. The queue holds until the edit ends
//! (`queue_hold.rs`).
//!
//! The person's own draft is never lost. The edit has a draft key of its own ([`edit_key`]), so the drafts store parks
//! the session's draft under the session's key while the edit shows, and gives it back when the edit ends
//! (`drafts.rs`). A `draft-` key stays in memory and never reaches the disk. A place with no store keeps the draft in
//! the edit itself.
//!
//! - Save (Enter, the Save pill): words only go in one call that rewrites the message and lets the queue go
//!   ([`QueueHold::save`]). Files and images go with `wb_queue_edit` once uploaded, as a sent message's do.
//! - Cancel (Esc, ✕ on the head or the row): the message and the queue go on as they were.
//! - The message left the queue another way (sent now, taken back, from another device): the edit stays as the
//!   session's draft, in front of the parked one, with a note.
//!
//! Its rules are `nexus_desktop_models::queued_edit`, its drawing `nexus_desktop_ui::queued_edit`.

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::attached_files::SentFile;
use super::drafts::ParkedDraft;
use super::queue_hold::QueueHold;
use super::{View, Workspace, message_editor};
use crate::attachments::Draft;
use crate::code::Block;
use crate::i18n::tr;
pub(super) use crate::models::queued_edit::{Before, LEFT_QUEUE, can_save, changed, edit_key};
use crate::palette::Palette;
pub(super) use crate::ui::queued_edit::{RESTING_OPACITY, edit_head, editing_row, hold_note, save_pill};

/// A queued message being rewritten in the composer. While it lives, the queue holds.
pub(super) struct QueuedEdit {
    hold: QueueHold,
    /// The message as the edit found it, to tell an unchanged Save.
    before: Before,
    /// The person's draft, kept here when the place has no drafts store to park it in.
    stashed: Option<ParkedDraft>,
    /// A Save with files or images is on its way.
    saving: bool,
}

impl QueuedEdit {
    pub(super) fn seq(&self) -> i64 {
        self.hold.seq()
    }
}

/// How the edit ends.
enum Outcome {
    /// Nothing changes: the hold goes and the queue goes on.
    Cancel,
    /// New words: one call rewrites the message and lets the queue go.
    Save(String),
    /// A `wb_queue_edit` with files or images already rewrote it and let the queue go.
    Saved,
}

/// The draft the edit shows when the message left the queue: the edit first, then the person's own words and files.
pub(super) fn carried(edit: ParkedDraft, mine: ParkedDraft) -> ParkedDraft {
    let text = match (edit.text.trim(), mine.text.trim()) {
        (_, "") => edit.text,
        ("", _) => mine.text,
        _ => format!("{}\n\n{}", edit.text, mine.text),
    };
    let mut images = edit.images;
    images.extend(mine.images);
    let mut files = edit.files;
    files.extend(mine.files);
    ParkedDraft {
        text,
        images,
        files,
        problem: None,
    }
}

impl Workspace {
    /// Whether a queued message is being rewritten in the composer: a Code session's, or a Gateway chat's
    /// (`chat_queue.rs`).
    pub(super) fn queued_editing(&self) -> bool {
        self.queued_edit().is_some() || self.chat_rewriting()
    }

    fn queued_edit(&self) -> Option<&QueuedEdit> {
        match &self.view {
            View::Code(view) => view.dock.queued_edit.as_ref(),
            _ => None,
        }
    }

    fn queued_edit_mut(&mut self) -> Option<&mut QueuedEdit> {
        match &mut self.view {
            View::Code(view) => view.dock.queued_edit.as_mut(),
            _ => None,
        }
    }

    /// Whether the open session is `thread` and rewrites `seq`: a Save's answer lands only on its own edit.
    fn rewrites(&self, thread: &str, seq: i64) -> bool {
        matches!(&self.view, View::Code(view) if view.id == thread && view.dock.rewriting() == Some(seq))
    }

    /// The pencil on an "On queue" row: move message `seq` (`text`) into the composer. The person's draft is parked
    /// first, and comes back when the edit ends.
    pub(super) fn edit_queued(&mut self, seq: i64, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.queued_edit().is_some_and(|edit| edit.saving) {
            return;
        }
        // Another row's edit ends first, as its Cancel.
        if self.queued_edit().is_some() {
            self.end_queued_edit(Outcome::Cancel, window, cx);
        }
        let View::Code(view) = &self.view else {
            return;
        };
        let thread = view.id.clone();
        let Some(runs) = self.runs(&thread) else {
            return;
        };
        // What the person typed is in the store now, under the session's key. With no store, the edit keeps it.
        self.sync_draft(window, cx);
        let stashed = self.draft_owner(cx).is_none().then(|| self.capture_draft(cx));
        // Its files come back as chips when they are all still on this computer, as a sent message's Edit.
        let (body, files) = super::attached_files::restorable(text, std::path::Path::is_file);
        let before = Before {
            text: body.clone(),
            files: files.iter().map(|file| file.name.clone()).collect(),
        };
        let View::Code(view) = &mut self.view else {
            return;
        };
        view.dock.fresh = None;
        view.dock.queued_edit = Some(QueuedEdit {
            hold: QueueHold::new(runs, thread, seq),
            before,
            stashed,
            saving: false,
        });
        self.composer.set_note(None, cx);
        // The edit's own key: the store parks the session's draft and the composer shows the message.
        self.sync_draft(window, cx);
        self.replace_draft(
            ParkedDraft {
                text: body,
                ..Default::default()
            },
            window,
            cx,
        );
        self.attach(files.iter().map(SentFile::incoming).collect(), cx);
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Enter or Save while a queued message is rewritten, in a Code session or a Gateway chat. True when an edit
    /// was open: the keys were its.
    pub(super) fn save_queued_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.view {
            View::Code(_) => self.save_code_edit(window, cx),
            View::Chat => self.save_chat_rewrite(window, cx),
            _ => false,
        }
    }

    fn save_code_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(edit) = self.queued_edit() else {
            return false;
        };
        let text = self.composer.text.read(cx).value().trim().to_string();
        let attaching = self.composer.state(cx).attaching;
        if !can_save(&text, self.draft.all().count(), attaching, edit.saving) {
            return true;
        }
        let files: Vec<String> = self.draft.files.iter().map(|file| file.name.clone()).collect();
        if !changed(&edit.before, &text, &files, self.draft.images.len()) {
            self.end_queued_edit(Outcome::Cancel, window, cx);
            return true;
        }
        if self.draft.is_empty() {
            self.end_queued_edit(Outcome::Save(text), window, cx);
            return true;
        }
        let View::Code(view) = &self.view else {
            return true;
        };
        let (thread, seq) = (view.id.clone(), edit.seq());
        let Some(runs) = self.runs(&thread) else {
            return true;
        };
        let draft = Draft {
            images: self.draft.images.clone(),
            files: self.draft.files.clone(),
            ..Default::default()
        };
        if let Some(edit) = self.queued_edit_mut() {
            edit.saving = true;
        }
        self.composer.set_note(None, cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let saved = message_editor::save_with(runs, thread.clone(), seq, text, draft).await;
            let landed = this.update_in(cx, |this, window, cx| {
                if !this.rewrites(&thread, seq) {
                    return;
                }
                match saved {
                    Ok(()) => this.end_queued_edit(Outcome::Saved, window, cx),
                    Err(error) => {
                        if let Some(edit) = this.queued_edit_mut() {
                            edit.saving = false;
                        }
                        this.composer.set_note(Some(error.into()), cx);
                        cx.notify();
                    }
                }
            });
            if landed.is_err() {
                log::debug!("a queued message's rewrite outlived its window");
            }
        })
        .detach();
        true
    }

    /// Esc, or ✕ on the composer's head or the row. True when an edit was open: the keys were its.
    pub(super) fn cancel_queued_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if matches!(self.view, View::Chat) {
            return self.cancel_chat_rewrite(window, cx);
        }
        match self.queued_edit() {
            None => false,
            Some(edit) if edit.saving => true,
            Some(_) => {
                self.end_queued_edit(Outcome::Cancel, window, cx);
                true
            }
        }
    }

    /// Close the edit: its draft empties, the hold goes as `outcome` says, and the person's draft comes back.
    fn end_queued_edit(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        // Nothing of the edit stays under its key.
        self.replace_draft(ParkedDraft::default(), window, cx);
        let View::Code(view) = &mut self.view else {
            return;
        };
        let Some(edit) = view.dock.queued_edit.take() else {
            return;
        };
        let seq = edit.seq();
        let saved = match outcome {
            Outcome::Cancel => false,
            Outcome::Save(text) => {
                edit.hold.save(text);
                true
            }
            Outcome::Saved => {
                edit.hold.edited();
                true
            }
        };
        if saved {
            view.dock.fresh = Some(seq);
        }
        // Back to the session's key: the store gives its parked draft back.
        self.sync_draft(window, cx);
        if let Some(mine) = edit.stashed {
            self.put_draft_on_screen(mine, window, cx);
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// After each change: a message rewritten here that left the queue another way ends its edit. The edit stays as
    /// the session's draft, in front of the person's, with a note.
    pub(super) fn follow_queued_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Code(view) = &self.view else {
            return;
        };
        let Some(edit) = &view.dock.queued_edit else {
            return;
        };
        let seq = edit.seq();
        let waiting = view
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Queued { seq: queued, .. } if *queued == seq));
        if edit.saving || waiting {
            return;
        }
        let mut stashed = None;
        // `carry_draft` moves what the composer shows to the session's key, in front of the parked draft.
        self.carry_draft(
            |this, _, _| {
                if let View::Code(view) = &mut this.view
                    && let Some(edit) = view.dock.queued_edit.take()
                {
                    // Nothing waits under that number: no hold to let go.
                    edit.hold.edited();
                    stashed = edit.stashed;
                }
            },
            window,
            cx,
        );
        if let Some(mine) = stashed {
            let edit = self.capture_draft(cx);
            self.put_draft_on_screen(carried(edit, mine), window, cx);
        }
        self.composer.set_note(Some(tr(LEFT_QUEUE)), cx);
        cx.notify();
    }

    /// The composer's head while a queued message is rewritten in it, in a Code session or a Gateway chat.
    pub(super) fn render_queued_edit_head(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.queued_editing() {
            return None;
        }
        // A chat's rows are in the box, as the classic composer's: no tray says the queue waits, so the head does.
        let classic = matches!(self.view, View::Chat) || !crate::paths::minimal_composer();
        Some(edit_head(
            "queued-edit",
            classic,
            palette,
            cx.listener(|this, _, window, cx| {
                this.cancel_queued_edit(window, cx);
            }),
        ))
    }

    /// Save, in the place of Stop, Send now and Send while a queued message is rewritten: the box's one primary.
    pub(super) fn render_queued_save(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let saving = self.queued_edit().is_some_and(|edit| edit.saving);
        let text = self.composer.text.read(cx).value();
        let enabled = can_save(
            &text,
            self.draft.all().count(),
            self.composer.state(cx).attaching,
            saving,
        );
        save_pill(
            "queued-edit-save",
            enabled,
            saving,
            palette,
            cx.listener(|this, _, window, cx| {
                this.save_queued_edit(window, cx);
            }),
        )
    }
}

#[cfg(test)]
#[path = "queued_edit_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "queued_edit_view_tests.rs"]
mod view_tests;
