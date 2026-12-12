//! The session composer, scoped to the side thread, with the session's one line (`composer.rs`): Attach, the text,
//! then dictation, Stop, Queue and Send. The model, effort and mode chips with their menus sit in a strip under the
//! box (`code_dock.rs`).
use super::composer::Section;
use super::*;
use crate::i18n::tr;
use crate::models::effort::EFFORTS;
use crate::motion;
use crate::palette::Palette;
use crate::ui::composer_parts::{
    LINE_TOOL_LIFT, attach_ring, classic_input, classic_toolbar, composer_frame, composer_line, composer_line_input,
    composer_line_tools, composer_shell, queue_pill, send_circle, stop_ring, toolbar_slot,
};
use crate::ui::menu::menu_box;
use crate::ui::menu::{MenuTrigger, menu_layer};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Enter, IndentInline, MoveDown, MoveUp, Textarea};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use nexus_desktop_composer::marks::chip;
use std::rc::Rc;

impl SideChat {
    /// Match the session composer: large text becomes a file, and mixed file/text pastes stay inline.
    pub(super) fn paste(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let pasted = crate::attachments::pasted(item);
        if !pasted.files.is_empty() {
            self.attach_files(pasted.files, cx);
            return pasted.take;
        }
        if !self.can_compose() || self.request.is_some() || self.secret_id.is_some() {
            return false;
        }
        let Some(file) =
            crate::services::text_paste::pasted_text_file(item, self.draft.all().map(|file| file.name.as_str()))
        else {
            return false;
        };
        // Already in memory: prepare synchronously so another paste sees the name we just reserved.
        let prepared = crate::attachments::prepare(vec![file]);
        self.problem = crate::attachments::merge(&mut self.draft, prepared);
        self.draft_revision = self.draft_revision.wrapping_add(1);
        cx.notify();
        true
    }

    /// Claim literal paste before the textarea's platform paste action can turn it into a file.
    pub(super) fn paste_as_text(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !crate::services::text_paste::paste_as_text_key(key)
            || !self.can_compose()
            || self.request.is_some()
            || self.secret_id.is_some()
            || !self.input.focus_handle(cx).is_focused(window)
        {
            return false;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.input.update(cx, |input, cx| input.replace(text, window, cx));
            cx.notify();
        }
        true
    }

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |this, cx| this.attach_paths(paths, cx));
            }
        })
        .detach();
    }

    fn attach_clipboard(&mut self, cx: &mut Context<Self>) {
        let files = cx
            .read_from_clipboard()
            .map(|item| crate::attachments::pasted(&item).files)
            .unwrap_or_default();
        if files.is_empty() {
            self.note = Some("The clipboard has no images or files to attach".into());
            cx.notify();
        } else {
            self.attach_files(files, cx);
        }
    }

    /// Attach and its menu, as the session composer's.
    fn render_attach(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.attach_open;
        let button = attach_ring("attach-side-file", open, p)
            .when(!open, |button| {
                button.tooltip(|window, cx| Tooltip::new("Add files and more").build(window, cx))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.attach_open = !this.attach_open;
                    this.settings = None;
                    cx.notify();
                }),
            );
        let item = |id: &'static str, icon: Lucide, label: &'static str, keys: Option<&'static str>| {
            h_flex()
                .id(id)
                .h(px(30.))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|style| style.bg(p.menu_hover))
                .child(crate::ui::buttons::glyph(icon, p.icon).size(px(15.)))
                .child(div().flex_1().child(label))
                .when_some(keys, |row, keys| {
                    row.child(div().text_size(px(12.)).text_color(p.faint).child(keys))
                })
        };
        let paste_keys = if cfg!(target_os = "macos") { "⌘V" } else { "Ctrl+V" };
        div()
            .relative()
            .child(button)
            .when_some(motion::presence("side-attach-menu", open, cx), |frame, phase| {
                let menu = menu_box("side-attach-menu", 232., p)
                    .text_size(px(13.))
                    .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.attach_open = false;
                        cx.notify();
                    }))
                    .child(
                        item("side-attach-files", Lucide::Paperclip, "Attach images or files", None).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.attach_open = false;
                                this.pick_files(cx);
                            }),
                        ),
                    )
                    .child(
                        item(
                            "side-attach-paste",
                            Lucide::Clipboard,
                            "Paste from clipboard",
                            Some(paste_keys),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.attach_open = false;
                            this.attach_clipboard(cx);
                        })),
                    );
                frame.child(menu_layer(phase.menu("side-attach-menu", 4., menu), Anchor::BottomLeft))
            })
    }

    /// The model and effort chips, each opening its menu above the composer.
    fn render_chips(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let model: SharedString = self
            .models
            .iter()
            .find(|m| Some(m.id.as_str()) == self.summary.model.as_deref())
            .map(|m| m.name.clone())
            .or_else(|| self.summary.model.clone())
            .unwrap_or_else(|| nexus_workbench::driver::label(self.summary.agent).to_string())
            .into();
        let efforts = self.efforts();
        let (mode, _) = crate::agents::modes::permission_copy(self.summary.agent, self.summary.permission_mode);
        let effort: SharedString = if efforts.is_empty() {
            mode.into()
        } else {
            EFFORTS
                .iter()
                .find(|(effort, _)| Some(*effort) == self.summary.effort)
                .map(|(_, label)| *label)
                .unwrap_or("Default")
                .into()
        };
        let open = self.settings;
        let tip = format!("Effort: {effort}; permissions: {mode}");
        let model_tip = model.clone();
        h_flex()
            .min_w_0()
            .flex_shrink(1.)
            .child(
                div()
                    .min_w_0()
                    .flex_shrink(1.)
                    .relative()
                    .child(
                        chip(
                            "side-model",
                            Some(crate::agents::agent_maker(self.summary.agent)),
                            model,
                            open == Some(Section::Model),
                            p,
                        )
                        .debug_selector(|| "side-model".into())
                        .min_w_0()
                        .flex_shrink(1.)
                        .tooltip(move |window, cx| Tooltip::new(model_tip.clone()).build(window, cx))
                        .when(self.sending, |chip| chip.opacity(0.4))
                        .menu_trigger(
                            open == Some(Section::Model),
                            cx,
                            |this| this.settings == Some(Section::Model),
                            |this, window, cx| this.settings(Section::Model, window, cx),
                        ),
                    )
                    .when_some(
                        motion::presence("side-model-menu", open == Some(Section::Model), cx),
                        |frame, phase| {
                            let menu = phase.menu("side-model-menu", 4., self.render_model_menu(p, cx));
                            frame.child(menu_layer(menu, Anchor::BottomLeft))
                        },
                    ),
            )
            .child(
                div()
                    .relative()
                    .child(
                        crate::ui::dock_pieces::effort_chip(
                            "side-effort",
                            effort,
                            open == Some(Section::Effort),
                            false,
                            if efforts.is_empty() {
                                crate::ui::card_buttons::mode_icon(self.summary.permission_mode)
                            } else {
                                Lucide::Brain
                            },
                            p,
                        )
                        .debug_selector(|| "side-effort".into())
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .when(self.sending, |chip| chip.opacity(0.4))
                        .menu_trigger(
                            open == Some(Section::Effort),
                            cx,
                            |this| this.settings == Some(Section::Effort),
                            |this, window, cx| this.settings(Section::Effort, window, cx),
                        ),
                    )
                    .when_some(
                        motion::presence("side-effort-menu", open == Some(Section::Effort), cx),
                        |frame, phase| {
                            let menu = phase.menu("side-effort-menu", 4., self.render_effort_menu(p, cx));
                            frame.child(menu_layer(menu, Anchor::BottomLeft))
                        },
                    ),
            )
    }

    pub(super) fn render_message_composer(&self, window: &Window, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let remove = Rc::new(move |id, _: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |this, cx| {
                this.draft.remove(id);
                cx.notify();
            });
        });
        let weak = cx.weak_entity();
        let cancel: Rc<dyn Fn(u64, &mut Window, &mut App)> = Rc::new(move |id, _, cx| {
            let _ = weak.update(cx, |this, cx| this.cancel_upload(id, cx));
        });
        // A click on an image chip opens it full size, as the session composer's.
        let weak = cx.weak_entity();
        let open: Rc<dyn Fn(usize, &mut Window, &mut App)> = Rc::new(move |index, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                cx.emit(SideEvent::OpenImages(this.draft.images.clone(), index));
            });
        });
        let weak = cx.weak_entity();
        let paste = move |item: &ClipboardItem, _: &mut Window, cx: &mut App| {
            weak.update(cx, |this, cx| this.paste(item, cx)).unwrap_or(false)
        };
        let busy = self.summary.status.busy();
        let has_text =
            !(self.input.read(cx).value().trim().is_empty() && self.draft.is_empty() && self.replies.stack.is_empty());
        // A send in flight does not hold the next message: it waits in line (`commands.rs`).
        // A used-up budget fades Send, as the session's, and its tooltip says why; Enter still holds the message.
        let enabled = self.can_compose()
            && self.request.is_none()
            && self.secret_id.is_none()
            && has_text
            && self.budget.is_none();
        let send_tip: SharedString = self
            .budget
            .clone()
            .unwrap_or_else(|| {
                if busy {
                    "Send now: the agent reads it at its next step (Enter)".into()
                } else {
                    "Send".into()
                }
            })
            .into();
        // The minimal line or the classic toolbar takes each button (`minimal`).
        let minimal = crate::paths::minimal_composer();
        let mut send = Some(
            send_circle("send-side-chat", enabled, p)
                .debug_selector(|| "side-send".into())
                .tooltip(move |window, cx| Tooltip::new(send_tip.clone()).build(window, cx))
                .on_click(cx.listener(|this, _, window, cx| this.send(false, window, cx))),
        );
        let queue_tip: SharedString = format!(
            "Queue: sent when this turn ends ({})",
            crate::ui::composer_parts::queue_keys()
        )
        .into();
        let mut queue = Some(
            queue_pill("queue-side-chat", Lucide::ListOrdered, tr("Queue"), p)
                .debug_selector(|| "side-queue".into())
                .tooltip(move |window, cx| Tooltip::new(queue_tip.clone()).build(window, cx))
                .on_click(cx.listener(|this, _, window, cx| this.send(true, window, cx))),
        );
        let mut stop = Some(
            stop_ring("stop-side-chat", p.working(), cx.reduce_motion(), None, p)
                .debug_selector(|| "side-stop".into())
                // The session's Stop title: what stopping does to this agent (`interrupt_title`).
                .tooltip({
                    let title = crate::agents::ui(self.summary.agent).interrupt_title();
                    move |window, cx| Tooltip::new(title).build(window, cx)
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.command(
                        "wb_interrupt",
                        json!({"threadId":this.summary.id}),
                        false,
                        None,
                        window,
                        cx,
                    )
                })),
        );
        // A queued message rewritten here: Save takes the place of Stop, Queue and Send, so the box has one primary, as
        // the session's (`queued_edit.rs`).
        let rewriting = self.rewrite.is_some();
        let saving = self.rewrite.as_ref().is_some_and(|edit| edit.saving);
        let save_enabled =
            crate::models::queued_edit::can_save(&self.input.read(cx).value(), self.draft.all().count(), 0, saving);
        let mut save = Some(crate::ui::queued_edit::save_pill(
            "side-queued-save",
            save_enabled,
            saving,
            p,
            cx.listener(|this, _, window, cx| this.save_rewrite(window, cx)),
        ));
        let head = crate::ui::queued_edit::edit_head(
            "side-queued-edit",
            !minimal,
            p,
            cx.listener(|this, _, window, cx| {
                if this.rewrite.as_ref().is_some_and(|edit| !edit.saving) {
                    this.end_rewrite(false, window, cx);
                }
            }),
        );
        let focused = self.input.focus_handle(cx).contains_focused(window, cx);
        // The sent message's files stay over the composer while they go up, as the session's (`render_uploading`).
        let uploading = self.uploading.as_ref().filter(|draft| !draft.is_empty());
        let shown = uploading.is_some() || !self.draft.is_empty();
        // Up and Down recall what was sent, and Shift+Enter continues a list, as the session's (`keys.rs`).
        let shell = self
            .composer_keys(composer_shell(false, p), cx)
            .debug_selector(|| "side-chat-composer".into())
            // The head of a rewrite: what the box holds and how to leave it. It opens and closes in height.
            .child(motion::reveal(
                "side-queued-edit-reveal",
                rewriting,
                rewriting.then_some(head),
            ))
            // Stacked replies at the composer's top: they are part of the message being written (`replies_view.rs`).
            .children(self.render_reply_chips(p, cx))
            // The attachments open and close in height, as the session composer's.
            .child(motion::reveal(
                "side-draft-row",
                shown,
                shown.then(|| {
                    div()
                        .pt(px(14.))
                        .pr(px(12.))
                        .pl(px(16.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .when_some(uploading, |row, up| {
                            row.child(nexus_desktop_composer::attachment_chips::attachment_chips(
                                "side-uploading",
                                up,
                                p,
                                None,
                                Some(cancel),
                                None,
                            ))
                        })
                        .when(!self.draft.is_empty(), |row| {
                            row.child(nexus_desktop_composer::attachment_chips::attachment_chips(
                                "side-draft",
                                &self.draft,
                                p,
                                Some(remove),
                                None,
                                Some(open),
                            ))
                        })
                        .into_any_element()
                }),
            ))
            // Classic (Settings › Appearance › Minimal composer off): the stacked replies at the box's top, the text,
            // then a toolbar with Attach and the chips, as before the minimal composer.
            .map(|shell| {
                if minimal {
                    return shell;
                }
                shell
                    .child(classic_input(crate::workspace::Workspace::pill_textarea(
                        Textarea::new(&self.input)
                            .appearance(false)
                            .bordered(false)
                            .on_paste(paste.clone()),
                        self.workspace.clone().unwrap_or_else(WeakEntity::new_invalid),
                    )))
                    .child(
                        classic_toolbar()
                            .w_full()
                            .gap(px(3.))
                            .child(self.render_attach(p, cx))
                            .child(self.render_chips(p, cx))
                            .child(div().flex_1())
                            .children(self.render_dictation(p, cx))
                            .children(self.render_voice_button(p, cx))
                            .child(toolbar_slot("side-stop-slot", busy && !rewriting, taken(&mut stop)))
                            .child(toolbar_slot(
                                "side-queue-slot",
                                busy && enabled && !rewriting,
                                taken(&mut queue),
                            ))
                            .child(toolbar_slot(
                                "side-send-slot",
                                (!busy || enabled) && !rewriting,
                                taken(&mut send),
                            ))
                            .child(toolbar_slot("side-save-slot", rewriting, taken_any(&mut save))),
                    )
            })
            // One line, as the session's: Attach, the text, then the buttons that act on it.
            .when(minimal, |shell| {
                shell.child(
                    composer_line()
                        .child(
                            div()
                                .flex_none()
                                .pb(px(LINE_TOOL_LIFT))
                                .child(self.render_attach(p, cx)),
                        )
                        .child(composer_line_input(crate::workspace::Workspace::pill_textarea(
                            Textarea::new(&self.input)
                                .appearance(false)
                                .bordered(false)
                                .on_paste(paste),
                            self.workspace.clone().unwrap_or_else(WeakEntity::new_invalid),
                        )))
                        .child(
                            composer_line_tools()
                                // The session composer's mic, before Stop (`dictation.rs`).
                                .children(self.render_dictation(p, cx))
                                // Voice mode, before Stop and Send, as the session composer's (`voice.rs`).
                                .children(self.render_voice_button(p, cx))
                                // As the session's: Stop slides in as Send slides out (`toolbar_slot`), and once there
                                // is a message, Queue (after the turn) and Send (into it now) stand beside Stop. At rest,
                                // Send comes once there is something to send.
                                .child(toolbar_slot("side-stop-slot", busy && !rewriting, taken(&mut stop)))
                                .child(toolbar_slot(
                                    "side-queue-slot",
                                    busy && enabled && !rewriting,
                                    taken(&mut queue),
                                ))
                                .child(toolbar_slot(
                                    "side-send-slot",
                                    send_shown(busy, has_text, enabled) && !rewriting,
                                    taken(&mut send),
                                ))
                                .child(toolbar_slot("side-save-slot", rewriting, taken_any(&mut save))),
                        ),
                )
            })
            // While files are dragged over the window, the drop's outline, as the session composer's.
            .when(self.file_drag, |shell| {
                shell.child(crate::ui::composer_parts::drop_overlay(
                    crate::i18n::tr("Drop files to attach them"),
                    crate::attachments::drop_hint(crate::attachments::Target::Code),
                    p,
                ))
            });
        let menus = self.render_menus(window, p, cx);
        let frame = composer_frame(shell, focused || self.file_drag, p)
            // Up, Down, Enter and Tab go to the "/" or "@" menu while one is open, before the text takes them, as the
            // session composer's. Esc closes it (`render.rs`).
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.menu_move(false, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.menu_move(true, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                if !action.shift && !action.secondary && this.menu_pick(true, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                if this.menu_pick(false, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .children(menus);
        if !minimal {
            return frame.into_any_element();
        }
        // Under the box, as the session's strip (`composer_strip.rs`): the model, effort and mode chips.
        let strip = h_flex()
            .debug_selector(|| "side-composer-strip".into())
            .w_full()
            .min_h(px(28.))
            .pt(px(6.))
            .px(px(4.))
            .gap(px(2.))
            .flex_wrap()
            .child(self.render_chips(p, cx));
        v_flex().w_full().child(frame).child(strip).into_any_element()
    }
}

/// A button the minimal line or the classic toolbar takes: only one of them draws it.
fn taken(button: &mut Option<Stateful<Div>>) -> AnyElement {
    button
        .take()
        .map_or_else(|| div().into_any_element(), IntoElement::into_any_element)
}

/// The Save pill, which only one of the minimal line or the classic toolbar draws.
fn taken_any(element: &mut Option<AnyElement>) -> AnyElement {
    element.take().unwrap_or_else(|| div().into_any_element())
}

/// Whether the side chat's Send shows. At rest it comes once there is something to send, as the session's
/// (`composer_strip::send_shown`). While a turn runs it is "Send now", and shows once it can send.
fn send_shown(busy: bool, has_text: bool, enabled: bool) -> bool {
    if busy { enabled } else { has_text }
}

#[cfg(test)]
#[path = "message_composer_tests.rs"]
mod tests;
