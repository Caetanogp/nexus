//! The side composer's keys, as the session composer's (`composer.rs`): Up and Down in an empty composer walk back
//! through what was sent in the side chat, and Shift+Enter continues a Markdown list or quote (`text_keys`).
use super::*;
use crate::models::prompt_history;
use gpui_kit::component::input::{Enter, MoveDown, MoveUp};
use nexus_desktop_composer::text_keys;

impl SideChat {
    /// Up (`down` false) or Down in the composer: the next sent message, when the walk applies.
    pub(super) fn recall_sent(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_compose() {
            return false;
        }
        let entries = prompt_history::sent_prompts(&self.blocks, nexus_workbench::CONTINUE);
        let stepped = text_keys::recall(&self.input, down, &entries, &mut self.recall, window, cx);
        if stepped {
            cx.notify();
        }
        stepped
    }

    /// Shift+Enter: the next line of a Markdown list or quote, as the session's. False when a plain newline goes.
    fn markdown_newline(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let continued = text_keys::markdown_newline(&self.input, window, cx);
        if continued {
            cx.notify();
        }
        continued
    }

    /// Files dragged over the window will attach here, or not: the composer shows the drop outline.
    pub fn show_file_drag(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.file_drag != on {
            self.file_drag = on;
            cx.notify();
        }
    }

    /// The handlers on the composer's box: they take a key before the text field does.
    pub(super) fn composer_keys(&self, shell: Div, cx: &mut Context<Self>) -> Div {
        shell
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.recall_sent(false, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.recall_sent(true, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                if action.shift && !action.secondary && this.markdown_newline(window, cx) {
                    cx.stop_propagation();
                }
            }))
    }
}
