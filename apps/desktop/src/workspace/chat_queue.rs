//! Follow-ups queued in a Gateway chat while its answer streams, as the Nexus app's plain sessions (`plain-queue.ts`,
//! `use-plain-queue.ts`, drawn with `queued-chips.tsx`). Enter while an answer streams queues what is in the composer;
//! Ctrl+Enter (Cmd+Enter) queues it and sends it now, which stops the answer. Each queued message goes through the
//! app-owned execution path once the answer before it ends.
//!
//! The rule is `nexus_workbench::chat_queue`'s: a failed or stopped answer holds the queue until Resume, Send now goes
//! next however the answer ends, and a message Gateway never took goes back to the front, held. The queues are
//! kept per chat by the execution owner, including primary close-to-tray/reopen. A new chat's queue waits under its unique pending key until Gateway names the session.
//!
//! The chips are the Code session's Queued chips (`code_dock.rs`), inside the composer's box as the Nexus app draws
//! them for a plain session.
//!
//! A chip's pencil moves the message into the composer, with its images and files, as a Code session's does
//! (`queued_edit.rs`): the chip says "Editing", the queue waits, and Save takes the place of Send. The edit has a
//! draft key of its own, so the chat's draft is parked while it shows and comes back when it ends (`drafts.rs`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::chat_queue::{self, Item, Outcome, Queues};

use super::code_dock::{icon_button, text_button};
use super::drafts::ParkedDraft;
use super::queued_edit::{self, LEFT_QUEUE, RESTING_OPACITY};
use super::{View, Workspace, glyph};
use crate::attachments::Draft;
use crate::i18n::tr;
use crate::motion;
use crate::palette::Palette;

/// The window's chat queues, the queued message sent last until Gateway stores it, and a chip's rewrite.
pub(super) struct ChatQueue {
    pub(super) queues: Queues<Draft>,
    /// The turn that sent a queued message, and the message: put back if Gateway never takes it.
    pub(super) sent: Option<(u64, Item<Draft>)>,
    /// The queue's pause while a message is rewritten (`Queue::set_editing`). Other paths clear it when the chat or
    /// the message goes.
    pub(super) editing: Option<u64>,
    /// The message rewritten in the composer: its chat's queue key and `seq`. It names the edit's draft key, and only
    /// the edit's own paths end it (`follow_chat_rewrite` notices the rest).
    pub(super) rewriting: Option<(String, u64)>,
    /// The message as the rewrite found it, to tell an unchanged Save.
    before: Before,
    /// The person's draft, kept here when the chat has no drafts store to park it in.
    stashed: Option<ParkedDraft>,
    /// The message just saved: its chip fades its new words in.
    pub(super) fresh: Option<u64>,
}

/// A queued message's words and the attachments it carried.
#[derive(Default)]
struct Before {
    text: String,
    attachments: Vec<u64>,
}

impl ChatQueue {
    pub(super) fn new(_: &mut Window, _: &mut Context<Workspace>) -> ChatQueue {
        ChatQueue {
            queues: Queues::default(),
            sent: None,
            editing: None,
            rewriting: None,
            before: Before::default(),
            stashed: None,
            fresh: None,
        }
    }
}

/// The ids of what goes with a message, in order: an unchanged Save keeps the same ones.
fn attachment_ids(draft: &Draft) -> Vec<u64> {
    draft.all().map(|attachment| attachment.id).collect()
}

impl Workspace {
    /// The chat on screen's queue key: its session id, or none yet for a new chat.
    fn queue_key(&self, cx: &App) -> String {
        self.gateway_queue_key()
            .unwrap_or_else(|| self.open_chat.head(cx).id().map(String::from).unwrap_or_default())
    }

    /// Queue what the composer holds behind the answer; `now`: and send it next at once, stopping the answer.
    #[cfg(test)]
    pub(super) fn enqueue_chat(
        &mut self,
        prompt: String,
        attachments: Draft,
        now: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.try_enqueue_chat(prompt, attachments, now, window, cx);
    }
    pub(super) fn try_enqueue_chat(
        &mut self,
        prompt: String,
        attachments: Draft,
        now: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.navigation_allowed() {
            return false;
        }
        self.sync_gateway_chat(window, cx);
        if !self.chat_binding_current(cx) {
            return false;
        }
        self.refresh_gateway_queues(cx);
        let key = self.queue_key(cx);
        let seq = self.chat_queue.queues.enqueue(&key, prompt, attachments);
        self.commit_gateway_queues(cx);
        if now {
            self.send_queued_now(seq, window, cx);
        }
        cx.notify();
        self.chat_binding_current(cx)
    }

    /// Send a queued message now: it stops the answer and goes next; with no answer running, it goes at once.
    fn send_queued_now(&mut self, seq: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.navigation_allowed() {
            return;
        }
        self.sync_gateway_chat(window, cx);
        self.refresh_gateway_queues(cx);
        let key = self.queue_key(cx);
        if self.chat_turns.asking.is_some() || self.chat_busy() {
            self.chat_queue.queues.send_now(&key, seq);
            self.commit_gateway_queues(cx);
            self.stop(window, cx);
        } else {
            self.chat_queue.queues.update(&key, |queue| {
                queue.promote(seq);
                queue.resume();
            });
            self.commit_gateway_queues(cx);
            self.send_first_queued(true, cx);
        }
    }

    /// Resume a held queue: its first message goes now if nothing runs, else when the answer ends.
    pub(super) fn resume_chat_queue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.navigation_allowed() {
            return;
        }
        self.sync_gateway_chat(window, cx);
        self.refresh_gateway_queues(cx);
        let key = self.queue_key(cx);
        self.chat_queue.queues.update(&key, |queue| queue.resume());
        self.commit_gateway_queues(cx);
        if !self.chat_busy() {
            self.send_first_queued(false, cx);
        }
        cx.notify();
    }

    /// The first queued message goes; `now`: the person sent it now, so a rewrite of another one does not hold it.
    fn send_first_queued(&mut self, now: bool, cx: &mut Context<Self>) {
        if !self.ensure_gateway_execution(cx) {
            return;
        }
        if !self.navigation_allowed() {
            return;
        }
        self.refresh_gateway_queues(cx);
        let key = self.queue_key(cx);
        let take = |queue: &mut chat_queue::Queue<Draft>| if now { queue.take_now() } else { queue.take() };
        if let Some(item) = self.chat_queue.queues.update(&key, take) {
            self.commit_gateway_queues(cx);
            self.send_queued(item, cx);
        }
    }

    /// A queued message goes, through the chat's own send path.
    pub(super) fn send_queued(&mut self, item: Item<Draft>, cx: &mut Context<Self>) {
        let key = self.queue_key(cx);
        if self.chat_queue.editing == Some(item.seq) {
            self.chat_queue.editing = None;
        }
        if self.try_ask(item.text.clone(), item.payload.clone(), cx) {
            self.chat_queue.sent = Some((self.chat_turns.turn, item));
            self.commit_gateway_queues(cx);
        } else if self.chat_binding_current(cx) {
            // Same authorized owner, refused admission: preserve the exact item, held, without retrying.
            self.refresh_gateway_queues(cx);
            self.chat_queue.queues.update(&key, |queue| queue.put_back(item));
            self.commit_gateway_queues(cx);
        }
    }

    /// The chat's answer to `turn` ended: the queue sends its next message, or holds.
    pub(super) fn chat_answer_ended(&mut self, turn: u64, outcome: Outcome, cx: &mut Context<Self>) {
        // A spoken turn waiting on this answer hears it (`chat_voice.rs`).
        super::chat_voice::answer_ended(self, turn, cx);
        let key = self.queue_key(cx);
        let next = super::live_chat::settle_receipt(
            &mut self.chat_queue.queues,
            &mut self.chat_queue.sent,
            &key,
            turn,
            outcome,
        );
        if let Some(item) = next {
            self.send_queued(item, cx);
        }
    }

    /// Gateway stored the question asked in `turn`: a queued message sent then is taken.
    pub(super) fn chat_question_stored(&mut self, turn: u64) {
        self.chat_queue.sent.take_if(|(sent, _)| *sent == turn);
    }

    /// Gateway named the new chat: its queue moves to the session's id, and a rewrite in it with it.
    pub(super) fn chat_queue_named(&mut self, id: &str) {
        self.chat_queue.queues.rename("", id);
        if let Some((key, _)) = &mut self.chat_queue.rewriting
            && key.is_empty()
        {
            *key = id.to_string();
        }
    }

    /// The chat on screen goes (another chat, or a new one); an answer still running was stopped. What waits in its
    /// queue is held for when it opens again, since no answer will end to send it. A new chat's has no session to
    /// come back to, so it goes.
    pub(super) fn chat_queue_leave(&mut self, cx: &App) {
        self.chat_queue.editing = None;
        let key = self.queue_key(cx);
        self.chat_queue.queues.update(&key, |queue| queue.set_editing(None));
        if let Some((_, item)) = self.chat_queue.sent.take() {
            self.chat_queue.queues.update(&key, |queue| queue.put_back(item));
        }
        if key.is_empty() {
            self.chat_queue.queues.clear(&key);
        } else {
            self.chat_queue.queues.hold(&key);
        }
    }

    /// Whether a queued message of the chat on screen is rewritten in the composer.
    pub(super) fn chat_rewriting(&self) -> bool {
        matches!(self.view, View::Chat) && self.chat_queue.rewriting.is_some()
    }

    /// The pencil on a chip: move queued message `seq` into the composer, with what goes with it. The chat's draft is
    /// parked first, and comes back when the rewrite ends.
    pub(super) fn edit_queued_chat(&mut self, seq: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.navigation_allowed() {
            return;
        }
        self.sync_gateway_chat(window, cx);
        self.refresh_gateway_queues(cx);
        let key = self.queue_key(cx);
        let Some(item) = self
            .chat_queue
            .queues
            .get(&key)
            .and_then(|queue| queue.items().iter().find(|item| item.seq == seq))
            .cloned()
        else {
            return;
        };
        // Another chip's rewrite ends first, as its Cancel.
        if self.chat_queue.rewriting.is_some() {
            self.end_chat_rewrite(false, window, cx);
        }
        // What the person typed is in the store now, under the chat's key. With no store, the rewrite keeps it.
        self.sync_draft(window, cx);
        let stashed = self.draft_owner(cx).is_none().then(|| self.capture_draft(cx));
        self.chat_queue.editing = Some(seq);
        self.chat_queue.rewriting = Some((key.clone(), seq));
        self.chat_queue.before = Before {
            text: item.text.clone(),
            attachments: attachment_ids(&item.payload),
        };
        self.chat_queue.stashed = stashed;
        self.chat_queue.fresh = None;
        // Nothing in the queue goes while the person rewrites (`Queue::set_editing`).
        self.chat_queue
            .queues
            .update(&key, |queue| queue.set_editing(Some(seq)));
        self.commit_gateway_queues(cx);
        self.composer.set_note(None, cx);
        // The rewrite's own key: the store parks the chat's draft and the composer shows the message.
        self.sync_draft(window, cx);
        self.replace_draft(
            ParkedDraft {
                text: item.text,
                images: item.payload.images,
                files: item.payload.files,
                problem: None,
            },
            window,
            cx,
        );
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Enter or Save while a chip is rewritten. True when a rewrite was open: the keys were its.
    pub(super) fn save_chat_rewrite(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((key, seq)) = self.chat_queue.rewriting.clone() else {
            return false;
        };
        if !self.navigation_allowed() {
            return true;
        }
        let text = self.composer.text.read(cx).value().trim().to_string();
        let attaching = self.composer.state(cx).attaching;
        if !queued_edit::can_save(&text, self.draft.all().count(), attaching, false) {
            return true;
        }
        let unchanged = text == self.chat_queue.before.text.trim()
            && attachment_ids(&self.draft) == self.chat_queue.before.attachments;
        if !unchanged {
            self.sync_gateway_chat(window, cx);
            self.refresh_gateway_queues(cx);
            let payload = Draft {
                images: self.draft.images.clone(),
                files: self.draft.files.clone(),
                ..Default::default()
            };
            self.chat_queue
                .queues
                .update(&key, |queue| queue.replace(seq, text, payload));
            self.commit_gateway_queues(cx);
        }
        self.end_chat_rewrite(!unchanged, window, cx);
        true
    }

    /// Esc, or ✕ on the composer's head or the chip. True when a rewrite was open.
    pub(super) fn cancel_chat_rewrite(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.chat_queue.rewriting.is_none() {
            return false;
        }
        self.end_chat_rewrite(false, window, cx);
        true
    }

    /// Close the rewrite: its draft empties, the queue goes on, and the person's draft comes back.
    fn end_chat_rewrite(&mut self, saved: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Nothing of the rewrite stays under its key.
        self.replace_draft(ParkedDraft::default(), window, cx);
        let Some((_, seq)) = self.chat_queue.rewriting.take() else {
            return;
        };
        if saved {
            self.chat_queue.fresh = Some(seq);
        }
        let stashed = self.chat_queue.stashed.take();
        self.release_chat_pause(cx);
        // Back to the chat's key: the store gives its parked draft back.
        self.sync_draft(window, cx);
        if let Some(mine) = stashed {
            self.put_draft_on_screen(mine, window, cx);
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// The pause of a rewrite goes: the queue goes on. An answer that ended meanwhile left its next message waiting,
    /// so it goes now.
    fn release_chat_pause(&mut self, cx: &mut Context<Self>) {
        self.chat_queue.editing = None;
        let key = self.queue_key(cx);
        if self
            .chat_queue
            .queues
            .get(&key)
            .is_none_or(|queue| queue.editing().is_none())
        {
            return;
        }
        self.chat_queue.queues.update(&key, |queue| queue.set_editing(None));
        self.commit_gateway_queues(cx);
        if self.chat_turns.asking.is_none() && !self.chat_busy() {
            self.send_first_queued(false, cx);
        }
    }

    /// After each change: a rewrite whose chat went, or whose pause another path ended, closes. A message that left
    /// the queue meanwhile (sent, taken back) leaves the edit as the chat's draft, in front of the person's, with a
    /// note.
    pub(super) fn follow_chat_rewrite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, seq)) = self.chat_queue.rewriting.clone() else {
            return;
        };
        if !matches!(self.view, View::Chat) || self.queue_key(cx) != key {
            // Another place is open: the store already parked the edit and showed that place's draft.
            self.chat_queue.rewriting = None;
            self.chat_queue.stashed = None;
            return;
        }
        let waiting = self
            .chat_queue
            .queues
            .get(&key)
            .is_some_and(|queue| queue.items().iter().any(|item| item.seq == seq));
        if waiting && self.chat_queue.editing == Some(seq) {
            return;
        }
        if waiting {
            // The pause went another way (the chat was released): the rewrite ends as its Cancel.
            self.end_chat_rewrite(false, window, cx);
            return;
        }
        let mut stashed = None;
        // `carry_draft` moves what the composer shows to the chat's key, in front of the parked draft.
        self.carry_draft(
            |this, _, _| {
                this.chat_queue.rewriting = None;
                stashed = this.chat_queue.stashed.take();
            },
            window,
            cx,
        );
        if let Some(mine) = stashed {
            let edit = self.capture_draft(cx);
            self.put_draft_on_screen(queued_edit::carried(edit, mine), window, cx);
        }
        self.release_chat_pause(cx);
        self.composer.set_note(Some(tr(LEFT_QUEUE)), cx);
        cx.notify();
    }

    /// The rewrite's words, kept when the window closes to the tray (`gateway_chat/lifecycle.rs`).
    pub(super) fn gateway_rewrite_text(&self, cx: &App) -> String {
        self.composer.text.read(cx).value().to_string()
    }

    /// A window that opens again with a rewrite open: it opens again on its message, with the words kept. A message
    /// that left the queue meanwhile leaves the words in the composer.
    pub(super) fn restore_gateway_rewrite(
        &mut self,
        seq: u64,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = self.queue_key(cx);
        if self
            .chat_queue
            .queues
            .get(&key)
            .is_some_and(|queue| queue.items().iter().any(|item| item.seq == seq))
        {
            self.edit_queued_chat(seq, window, cx);
            if self.chat_queue.rewriting.is_some() {
                self.composer.text.update(cx, |input, cx| {
                    input.set_value(super::slash::mention::pills::content(&text), window, cx)
                });
            }
        } else if !text.trim().is_empty() {
            let current = self.composer.text.read(cx).value().to_string();
            let merged = if current.is_empty() {
                text
            } else {
                format!("{current}\n\n{text}")
            };
            self.composer.text.update(cx, |input, cx| {
                input.set_value(super::slash::mention::pills::content(&merged), window, cx)
            });
        }
    }

    /// The Queued chips over the composer's text, while the chat answers or its queue is held.
    pub(super) fn render_chat_queue(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !matches!(self.view, View::Chat) {
            return None;
        }
        let queue = self
            .chat_queue
            .queues
            .get(&self.queue_key(cx))
            .filter(|queue| !queue.is_empty())?;
        let held = queue.held();
        // A rewrite pauses the queue: it stays on screen after the answer ends, waiting for Save or Cancel.
        let paused = queue.editing().is_some();
        if !held && !paused && self.chat_turns.asking.is_none() && !self.chat_busy() {
            return None;
        }
        let count = queue.items().len();
        let rewriting = self.chat_queue.rewriting.as_ref().map(|(_, seq)| *seq);
        let rows = queue.items().iter().enumerate().map(|(ix, item)| {
            let seq = item.seq;
            let attachments = attachment_count(&item.payload);
            // The message rewritten in the composer keeps its place and says so; its ✕ cancels the rewrite.
            if rewriting == Some(seq) {
                return queued_edit::editing_row(("chat-queued", ix), true, palette)
                    .child(
                        icon_button(("chat-queued-cancel", ix), Lucide::X, palette)
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tr("Cancel the edit")).build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.cancel_chat_rewrite(window, cx);
                            })),
                    )
                    .into_any_element();
            }
            let chip = h_flex()
                .id(("chat-queued", ix))
                .w_full()
                .h(px(32.))
                .px(px(10.))
                .gap(px(8.))
                .rounded(px(10.))
                .border_1()
                .border_color(palette.border)
                .bg(palette.background)
                .text_size(px(13.))
                .child(
                    div()
                        .flex_none()
                        .font_family("Geist Mono")
                        .text_size(px(11.5))
                        .text_color(palette.faint)
                        .child((ix + 1).to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .child(chat_queue::chip_text(&item.text, attachments)),
                );
            // While another message is rewritten, the rest of the queue rests: readable, and still.
            if rewriting.is_some() {
                return motion::fade_to(chip.cursor_default(), ("chat-queued-resting", ix), RESTING_OPACITY)
                    .into_any_element();
            }
            let chip = chip
                .child(
                    text_button(("chat-queued-send-now", ix), "Send now", false, palette)
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("Send now: stops this answer and sends it")
                                .build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.send_queued_now(seq, window, cx);
                            cx.notify();
                        })),
                )
                .child(
                    icon_button(("chat-queued-edit", ix), Lucide::Pencil, palette)
                        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Edit").build(window, cx))
                        .on_click(cx.listener(move |this, _, window, cx| this.edit_queued_chat(seq, window, cx))),
                )
                .child(
                    icon_button(("chat-queued-take-back", ix), Lucide::X, palette)
                        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Take back").build(window, cx))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !this.navigation_allowed() {
                                return;
                            }
                            this.refresh_gateway_queues(cx);
                            let key = this.queue_key(cx);
                            this.chat_queue.queues.update(&key, |queue| queue.remove(seq));
                            this.commit_gateway_queues(cx);
                            this.focus_composer(window, cx);
                            cx.notify();
                        })),
                );
            // A message just saved fades its new words in.
            if self.chat_queue.fresh == Some(seq) {
                return motion::fade_in(chip, ("chat-queued-fresh", seq)).into_any_element();
            }
            chip.into_any_element()
        });
        let head = h_flex()
            .gap(px(6.))
            .text_size(px(12.))
            .text_color(palette.muted)
            .child(glyph(Lucide::ListOrdered, palette.faint))
            .child(format!(
                "{} · {count}",
                if held {
                    "Held"
                } else if paused {
                    "Paused"
                } else {
                    "Queued"
                }
            ))
            .child(div().text_color(palette.faint).child(if held {
                "the last answer did not finish, so these wait for you"
            } else if paused {
                "the queue waits while you edit"
            } else {
                "sent in order when this answer ends"
            }))
            .when(held, |head| {
                head.child(div().flex_1()).child(
                    text_button("chat-queue-resume", "Resume", true, palette)
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("Send the next queued message").build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| this.resume_chat_queue(window, cx))),
                )
            });
        Some(
            v_flex()
                .id("chat-queue")
                .w_full()
                .pt(px(10.))
                .px(px(12.))
                .gap(px(4.))
                .child(head)
                // A long queue scrolls (about five chips show) instead of pushing the conversation off the window.
                .child(
                    v_flex()
                        .id("chat-queue-rows")
                        .w_full()
                        .max_h(px(168.))
                        .overflow_y_scroll()
                        .gap(px(4.))
                        .children(rows),
                )
                .into_any_element(),
        )
    }
}

fn attachment_count(draft: &Draft) -> usize {
    draft.images.len() + draft.files.len()
}
