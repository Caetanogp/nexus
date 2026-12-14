//! Up and Down in a Code session's empty composer: the walk through what the person sent. The walk's rules live in
//! the models crate (`nexus_desktop_models::prompt_history`); this file reads and writes the composer.

use gpui_kit::{Context, Window};

use super::{View, Workspace};
pub(super) use crate::models::prompt_history::{Caret, Walk, recall, sent_prompts};

impl Workspace {
    /// Up (`down` false) or Down in the composer of an open Code session: one step through the messages the person
    /// sent in it. False when the key is not a step, so the text moves the caret as usual.
    pub(super) fn recall_sent(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let View::Code(view) = &self.view else {
            return false;
        };
        if view.pending.is_some() {
            return false;
        }
        let composer = self.composer.text.read(cx);
        let text = composer.value().to_string();
        let selected = composer.selected_range();
        let entries = sent_prompts(&view.blocks, nexus_workbench::CONTINUE);
        let Some(step) = recall(down, &text, selected, &entries, view.recall.as_ref()) else {
            return false;
        };
        if let View::Code(view) = &mut self.view {
            view.recall = step.walk;
        }
        let at = match step.caret {
            Caret::Start => 0,
            Caret::End => step.text.len(),
        };
        self.composer
            .edit(cx, |composer, _| composer.empty = step.text.trim().is_empty());
        self.composer.text.update(cx, |state, cx| {
            if state.value().as_ref() != step.text {
                state.set_value(step.text, window, cx);
            }
            state.set_selected_range(at..at, cx);
        });
        cx.notify();
        true
    }
}

#[cfg(test)]
#[path = "prompt_history_tests.rs"]
mod workspace_tests;
