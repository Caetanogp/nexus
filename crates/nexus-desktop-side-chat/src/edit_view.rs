//! Rewind's confirmation and the editor in a message's place, drawn as the session's (`code_view.rs`'s
//! `render_rewind_confirm` and `render_editor`).
use super::edit::{Editing, Rewinding, edit_attachments};
use super::*;
use crate::palette::Palette;
use crate::ui::card_buttons::answer_button;
use crate::ui::glass::FloatingGround;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use nexus_desktop_composer::message_editor;

impl SideChat {
    /// Rewind's confirmation under a message: what it does and what it leaves, then Cancel and Rewind.
    pub(super) fn render_rewind_confirm(
        &self,
        rewinding: &Rewinding,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = rewinding.busy;
        v_flex()
            .w(px(300.))
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(12.))
            .floating_ground(12., p.pop, false, &p)
            .shadow_md()
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Rewind to before this message?"),
            )
            .child(div().text_size(px(12.5)).line_height(px(18.)).text_color(p.muted).child(
                "The prompt returns to the composer. Later messages stay visible, dimmed. Files, past commands, \
                 connector changes, and pushes stay unchanged.",
            ))
            .when_some(rewinding.error.clone(), |card, error| {
                card.child(div().text_size(px(12.5)).text_color(p.destructive).child(error))
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        answer_button("side-rewind-cancel", "Cancel", false, !busy, p)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_rewind(cx))),
                    )
                    .child(
                        answer_button(
                            "side-rewind-confirm",
                            if busy { "Rewinding…" } else { "Rewind" },
                            true,
                            !busy,
                            p,
                        )
                        .debug_selector(|| "side-rewind-confirm".into())
                        .on_click(cx.listener(|this, _, window, cx| this.confirm_rewind(window, cx))),
                    ),
            )
            .into_any_element()
    }

    /// The editor in a message's place, as the session's (`message_editor.rs`): the composer's field with the
    /// message's attachments, then the + that attaches, the mic, Esc, Cancel and Send, or, while the agent runs, why it
    /// waits, the mic and Stop and send; under it, the line that says what Send replaces.
    pub(super) fn render_editor(&self, editing: &Editing, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let phase = editing.phase;
        let running = self.summary.status.busy();
        let parts = editing.attachments.parts(edit_attachments, p, cx);
        let cancel = answer_button("side-edit-cancel", "Cancel", false, phase.cancellable(), p)
            .on_click(cx.listener(|this, _, window, cx| this.cancel_edit(window, cx)));
        let send = message_editor::send_button(
            "side-edit-send",
            phase,
            running,
            editing.error.is_some(),
            editing.empty(cx),
            p,
        )
        .on_click(cx.listener(|this, _, window, cx| this.send_edit(window, cx)));
        let dictation = self.render_edit_dictation(&editing.input, p, cx);
        let editor = message_editor::render(
            &editing.input,
            Some(parts),
            None,
            editing.error.clone().map(Into::into),
            dictation,
            running,
            cancel,
            send,
            p,
        )
        // Esc stops the editor's dictation, then leaves the editor, as the session's.
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                this.editor_escape(window, cx);
            }
        }));
        v_flex()
            .w_full()
            .items_end()
            .gap(px(8.))
            .child(editor)
            .child(message_editor::replaced_line(
                message_editor::replies_after(&self.blocks, editing.seq),
                p,
            ))
            .into_any_element()
    }
}
