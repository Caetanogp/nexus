//! Send now in a Code session (Ctrl+Enter), as Claude Code's queue: Enter queues a message for after the turn, and
//! Ctrl+Enter sends the composer's message into the turn under way, where the agent reads it at its next step. The turn
//! goes on. With nothing typed, the first queued message goes in instead.

use gpui_kit::{Context, Keystroke, Window};

use super::{View, Workspace};
use crate::code::Block;

/// Whether `keys` is Send now: Ctrl+Enter on macOS, where Ctrl+Enter is free, and Ctrl+Shift+Enter elsewhere, where
/// Ctrl+Enter is Cmd+Enter's.
pub(super) fn is_force(keys: &Keystroke) -> bool {
    let mods = &keys.modifiers;
    keys.key == "enter" && mods.control && !mods.platform && !mods.alt && mods.shift == !cfg!(target_os = "macos")
}

/// The keys that send a Code session's message into its running turn now.
pub(super) fn force_keys() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌃↩"
    } else {
        "Ctrl+Shift+Enter"
    }
}

impl Workspace {
    /// Sends the composer's message to the Code session, `queued` for after its turn or into it, unless it is a slash
    /// command run here.
    pub(super) fn submit_code_as(&mut self, queued: bool, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.composer.text.read(cx).value().trim().to_string();
        if self.pending_diff_comments().is_empty()
            && self.pending_replies().is_empty()
            && self.slash_submit(&prompt, window, cx)
        {
            return;
        }
        self.submit_code(self.slash_prompt(prompt, cx), queued, window, cx);
    }

    /// Send now (Ctrl+Enter) in a Code session. True when the keys were taken: elsewhere they do nothing here.
    pub(super) fn submit_forced(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !matches!(self.view, View::Code(_) | View::NewCode) || !self.navigation_allowed() {
            return false;
        }
        // A rewrite of a queued message is saved, not sent into the turn (`queued_edit.rs`).
        if self.save_queued_edit(window, cx) {
            return true;
        }
        self.sync_draft(window, cx);
        let typed = !self.composer.text.read(cx).value().trim().is_empty()
            || !self.draft.is_empty()
            || !self.pending_diff_comments().is_empty()
            || !self.pending_replies().is_empty();
        if typed {
            self.submit_code_as(false, window, cx);
        } else {
            self.steer_first_queued(cx);
        }
        true
    }

    /// The first queued message goes into the turn under way now, as its row's Send now. Not one being rewritten: its
    /// Save sends the new text.
    fn steer_first_queued(&mut self, cx: &mut Context<Self>) {
        let View::Code(view) = &self.view else {
            return;
        };
        let first = view.blocks.iter().find_map(|block| match block {
            Block::Queued { seq, .. } => Some(*seq),
            _ => None,
        });
        let (Some(seq), id) = (first, view.id.clone()) else {
            return;
        };
        if view.dock.rewriting() == Some(seq) || !self.begin_queue_action(seq) {
            return;
        }
        if let Some(runs) = self.runs(&id) {
            runs.queue_steer(id, seq);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::is_force;
    use gpui_kit::Keystroke;

    fn keys(source: &'static str) -> Keystroke {
        Keystroke::parse(source).unwrap_or_else(|error| panic!("{source}: {error}"))
    }

    #[test]
    fn only_send_nows_keys_send_now() {
        let force = if cfg!(target_os = "macos") {
            "ctrl-enter"
        } else {
            "ctrl-shift-enter"
        };
        assert!(is_force(&keys(force)));
        for other in [
            "enter",
            "shift-enter",
            "cmd-enter",
            "alt-enter",
            "ctrl-alt-enter",
            "ctrl-a",
        ] {
            assert!(!is_force(&keys(other)), "{other}");
        }
    }
}

#[cfg(test)]
#[path = "send_now_tests.rs"]
mod keys_tests;
