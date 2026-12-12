//! Rewind and Edit on a person's side message, as on a session's (`code_view.rs`, `user-message.tsx`). Rewind goes back
//! to before the message and puts it in the composer; Edit rewrites it in place and sends it in its stead. The later
//! messages stay, dimmed; files stay as they are. Both ask the engine (`wb_rewind_message`), so a side chat on a
//! server takes them too.
use super::*;
use crate::attachments::Draft;
use crate::models::code_turns::{EditCall, edit_calls, restored_draft};
use crate::workspace::message_editor::{self, EditAttachments, Phase};
use nexus_workbench::event::Image;

/// Rewind's confirmation under message `seq`.
pub(super) struct Rewinding {
    pub(super) seq: i64,
    pub(super) busy: bool,
    pub(super) error: Option<String>,
}

/// Message `seq` rewritten in place.
pub(super) struct Editing {
    pub(super) seq: i64,
    pub(super) input: Entity<TextareaState>,
    /// The message's images, then what the person adds or removes while editing.
    pub(super) attachments: EditAttachments,
    pub(super) phase: Phase,
    pub(super) error: Option<String>,
    _subscription: Subscription,
    /// Stop and send's wait for the stopped turn to end. It goes with the editor.
    _stop: Option<Task<()>>,
}

impl Editing {
    /// Whether Send has nothing to send yet: no text and no attachment, or an attach still being read.
    pub(super) fn empty(&self, cx: &App) -> bool {
        let held = &self.attachments;
        !message_editor::can_send(&self.input.read(cx).value(), held.count(), held.attaching, false)
    }
}

/// Where the side chat holds the attachments of the message being edited ([`message_editor::Slot`]).
pub(super) fn edit_attachments(this: &mut SideChat) -> Option<&mut EditAttachments> {
    this.editing.as_mut().map(|editing| &mut editing.attachments)
}

impl SideChat {
    /// Whether a message takes Rewind and Edit: the person's own, still in the conversation, while the side chat is
    /// reachable (`can_act_on`). Whether each takes a click while the agent runs is `action_now`.
    pub(super) fn can_edit(&self, linked: bool, rewound: bool) -> bool {
        self.can_compose() && !linked && !rewound
    }

    fn user_message(&self, seq: i64) -> Option<(String, Vec<Image>)> {
        self.blocks.iter().find_map(|block| match block.inner() {
            Block::User {
                seq: at,
                text,
                image_data,
                ..
            } if *at == seq => Some((text.clone(), image_data.clone())),
            _ => None,
        })
    }

    /// The field of the editor open in a message's place, if one is: dictation writes there while it is the editor's.
    pub(in crate::workspace) fn edit_input(&self) -> Option<&Entity<TextareaState>> {
        self.editing.as_ref().map(|editing| &editing.input)
    }

    /// Close the editor, and its dictation with it.
    fn close_editor(&mut self, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            cx.emit(SideEvent::EndEditDictation);
        }
    }

    pub(super) fn ask_rewind(&mut self, seq: i64, cx: &mut Context<Self>) {
        if self.summary.status.busy() {
            return;
        }
        self.close_editor(cx);
        self.rewinding = Some(Rewinding {
            seq,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    pub(super) fn cancel_rewind(&mut self, cx: &mut Context<Self>) {
        if !self.rewinding.as_ref().is_some_and(|rewinding| rewinding.busy) {
            self.rewinding = None;
            cx.notify();
        }
    }

    /// Rewind to before the message being confirmed: the message goes back to the composer, under what is typed.
    pub(super) fn confirm_rewind(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(seq) = self.rewinding.as_ref().filter(|r| !r.busy).map(|r| r.seq) else {
            return;
        };
        let Some((text, images)) = self.user_message(seq) else {
            return;
        };
        if let Some(rewinding) = &mut self.rewinding {
            rewinding.busy = true;
            rewinding.error = None;
        }
        let (thread, permit) = (self.summary.id.clone(), self.pending.permit());
        let rewind = self
            .runs
            .call("wb_rewind_message", json!({"threadId": thread, "seq": seq}));
        cx.spawn_in(window, async move |this, cx| {
            let answer = rewind.await.unwrap_or_else(|_| Err("The rewind was cancelled.".into()));
            let _ = this.update_in(cx, |this, window, cx| {
                if permit.check().is_err() || this.retired {
                    return;
                }
                match answer {
                    Ok(_) => {
                        this.rewinding = None;
                        let draft = crate::attachments::restored_images(&this.summary.id, seq, &images);
                        this.put_back(&text, draft, window, cx);
                        this.read_now();
                    }
                    Err(error) => {
                        if let Some(rewinding) = &mut this.rewinding {
                            rewinding.busy = false;
                            rewinding.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A rewound message back in the composer, under what is already typed, its attachments with it.
    fn put_back(&mut self, text: &str, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).value().to_string();
        let value = restored_draft(&typed, text);
        self.input.update(cx, |input, cx| input.set_value(value, window, cx));
        // Images by their stable ids, so a repeated restore adds none twice; files as an attach adds them.
        let Draft { images, files, .. } = draft;
        crate::attachments::append_restored(
            &mut self.draft,
            Draft {
                images,
                ..Draft::default()
            },
        );
        if !files.is_empty() {
            let prepared = crate::attachments::Prepared {
                files,
                ..Default::default()
            };
            if let Some(problem) = crate::attachments::merge(&mut self.draft, prepared) {
                self.problem = Some(problem);
            }
        }
        self.draft_revision = self.draft_revision.wrapping_add(1);
        self.input.focus_handle(cx).focus(window, cx);
    }

    /// Read the store now, rather than at the next poll (`active`).
    pub(super) fn read_now(&self) {
        if let Some(wake) = &self.wake {
            let _ = wake.unbounded_send(());
        }
    }

    /// Edit message `seq` in place: its text goes in an editor where the message was. It opens while the agent runs
    /// too; its primary then stops the turn before it sends (`stop_and_send`).
    pub(super) fn start_edit(&mut self, seq: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((text, images)) = self.user_message(seq) else {
            return;
        };
        let input = cx.new(|cx| TextareaState::new(window, cx).submit_on_enter(true).auto_grow(2, 12));
        input.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.focus(window, cx);
        });
        // Enter sends and Shift+Enter is a new line, as in the composer and the session's editor.
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                this.send_edit(window, cx);
            }
        });
        let attachments = EditAttachments::new(
            crate::attachments::restored_images(&self.summary.id, seq, &images),
            crate::attachments::Target::Code,
        );
        self.rewinding = None;
        // A dictation that writes into an earlier editor goes with it, and the quiet composer's stops.
        self.close_editor(cx);
        cx.emit(SideEvent::QuietDictation);
        self.editing = Some(Editing {
            seq,
            input,
            attachments,
            phase: Phase::Open,
            error: None,
            _subscription: subscription,
            _stop: None,
        });
        cx.notify();
    }

    pub(super) fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.as_ref().is_none_or(|editing| editing.phase.cancellable()) {
            self.close_editor(cx);
            self.input.focus_handle(cx).focus(window, cx);
            cx.notify();
        }
    }

    /// Send the edited message: rewind to before it, then send the new text with the editor's attachments. A failed
    /// rewind keeps the editor open with the error; a send that fails after the rewind puts the text and attachments
    /// back in the composer. While the agent runs, it stops the turn first (`stop_and_send`).
    pub(super) fn send_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.summary.status.busy() {
            self.stop_and_send(window, cx);
            return;
        }
        let thread = self.summary.id.clone();
        let Some(editing) = self.editing.as_mut().filter(|editing| editing.phase != Phase::Sending) else {
            return;
        };
        if editing.attachments.attaching > 0 {
            // An attach is still being read, perhaps one added while the turn stopped: nothing goes yet, and the
            // editor takes keys again.
            editing.phase = Phase::Open;
            cx.notify();
            return;
        }
        let text = editing.input.read(cx).value().to_string();
        let draft = editing.attachments.draft.clone();
        let Some([EditCall::Rewind { seq, .. }, EditCall::Send { text, .. }]) =
            edit_calls(&thread, editing.seq, &text, editing.attachments.count())
        else {
            // Emptied while the turn stopped: nothing goes, and the editor takes keys again.
            editing.phase = Phase::Open;
            cx.notify();
            return;
        };
        editing.phase = Phase::Sending;
        editing.error = None;
        // Send ends the editor's dictation first: the words in the field go, and none land after.
        cx.emit(SideEvent::EndEditDictation);
        let (runs, permit) = (self.runs.clone(), self.pending.permit());
        let rewind = runs.call("wb_rewind_message", json!({"threadId": thread, "seq": seq}));
        cx.spawn_in(window, async move |this, cx| {
            let rewind = rewind.await.unwrap_or_else(|_| Err("The rewind was cancelled.".into()));
            let rewound = rewind.is_ok();
            let answer = match rewind {
                Ok(_) => message_editor::send_edited(runs, thread, text.clone(), draft.clone()).await,
                Err(error) => Err(error),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if permit.check().is_err() || this.retired {
                    return;
                }
                match answer {
                    Ok(_) => {
                        this.close_editor(cx);
                        this.input.focus_handle(cx).focus(window, cx);
                        this.read_now();
                    }
                    Err(error) if rewound => {
                        this.close_editor(cx);
                        this.put_back(&text, draft, window, cx);
                        this.problem = Some(error);
                        this.read_now();
                    }
                    Err(error) => {
                        if let Some(editing) = &mut this.editing {
                            editing.phase = Phase::Open;
                            editing.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Stop and send: stop the running turn as the composer's Stop does (`wb_interrupt`), wait until the side chat no
    /// longer runs, then send the edit as usual (`send_edit`). A refused stop, or a turn that has not ended after
    /// `STOP_CHECKS` looks, leaves the editor open with why, nothing replaced. Cancel drops the wait with the editor.
    fn stop_and_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_compose() {
            return;
        }
        let Some(seq) = self
            .editing
            .as_ref()
            .filter(|editing| editing.phase == Phase::Open && !editing.empty(cx))
            .map(|editing| editing.seq)
        else {
            return;
        };
        // As the composer's Stop (`command`): the partial answer's reads end with the turn.
        self.suspend_partials();
        let (runs, permit) = (self.runs.clone(), self.pending.permit());
        let stop = runs.call("wb_interrupt", json!({"threadId": self.summary.id}));
        let wait = cx.spawn_in(window, async move |this, cx| {
            let stopped = stop.await.unwrap_or_else(|_| Err("The stop's answer was lost.".into()));
            let refused = this.update(cx, |this, cx| {
                if permit.check().is_err() || this.retired {
                    return true;
                }
                match stopped {
                    Ok(value) => {
                        this.take_summary(&value);
                        this.read_now();
                        false
                    }
                    Err(error) => {
                        if let Some(editing) = this.stopping_edit(seq) {
                            editing.phase = Phase::Open;
                            editing.error = Some(error);
                            cx.notify();
                        }
                        true
                    }
                }
            });
            if refused.unwrap_or(true) {
                return;
            }
            for _ in 0..message_editor::STOP_CHECKS {
                let done = this.update_in(cx, |this, window, cx| {
                    if permit.check().is_err() || this.retired || this.stopping_edit(seq).is_none() {
                        return true;
                    }
                    if this.summary.status.busy() {
                        return false;
                    }
                    this.send_edit(window, cx);
                    true
                });
                if done.unwrap_or(true) {
                    return;
                }
                cx.background_executor().timer(message_editor::STOP_CHECK).await;
            }
            if let Err(error) = this.update(cx, |this, cx| {
                if let Some(editing) = this.stopping_edit(seq) {
                    editing.phase = Phase::Open;
                    editing.error = Some(message_editor::STOP_FAILED.into());
                    cx.notify();
                }
            }) {
                log::debug!("Stop and send outlived its side chat: {error}");
            }
        });
        if let Some(editing) = &mut self.editing {
            editing.phase = Phase::Stopping;
            editing.error = None;
            editing._stop = Some(wait);
        }
        cx.notify();
    }

    /// The editor on message `seq`, while Stop and send waits for its turn to end.
    fn stopping_edit(&mut self, seq: i64) -> Option<&mut Editing> {
        self.editing
            .as_mut()
            .filter(|editing| editing.seq == seq && editing.phase == Phase::Stopping)
    }
}
