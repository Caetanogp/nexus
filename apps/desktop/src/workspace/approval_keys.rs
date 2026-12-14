//! The keys that answer a tool approval, as the Nexus app's `ApprovalPanel` (`composer.tsx`):
//!
//! - A new request focuses Allow, so Enter (or Space) allows it once. If you typed in the composer in the last
//!   1.5 seconds, the composer keeps focus, so its Enter does not approve a request.
//! - Esc never answers a card (the canon, `canon_transcript.py`'s approval cards). A reason with text keeps its Esc: it
//!   clears the reason; an empty one closes. A text field outside the card keeps its Esc too, and the Allow always menu
//!   closes on its own Esc. Esc in the find field closes find first (`code_find.rs`). While the card shows, Esc never
//!   stops the turn.
//! - For 600 ms after the card appears, Enter does not answer it, so a key meant for the composer misses it.
//!
//! Enter in the reason denies; that is its own field's event (`code_dock.rs`), under the same 600 ms.
//!
//! The keys' state and rules are `nexus_desktop_code_view::approval_keys`; this file reads the focus and acts.

use std::time::Instant;

use gpui_kit::*;
use nexus_workbench::event::Decision;

pub(super) use nexus_desktop_code_view::approval_keys::{ApprovalKeys, Focus, KeyAnswer, answer_key};

use super::code_dock::{Menu, PLAN_TOOL, QUESTION_TOOL};
use super::{View, Workspace};
use crate::code::Block;

impl Workspace {
    /// Whether the open Code session shows a tool approval card (not a question, a plan or a secret).
    fn tool_approval_shown(&self) -> bool {
        let View::Code(view) = &self.view else {
            return false;
        };
        self.runner.is_some()
            && self.open_secret_request().is_none()
            && matches!(view.dock.permissions.current(&view.blocks),
                Some(Block::Approval { tool, .. }) if tool != QUESTION_TOOL && tool != PLAN_TOOL)
    }

    /// Whether the card appeared too recently for its keys.
    pub(super) fn approval_arming(&self) -> bool {
        match &self.view {
            View::Code(view) => view.dock.keys.arming(Instant::now()),
            _ => false,
        }
    }

    /// Note a key in the composer: a request that appears right after it does not take the next Enter.
    pub(super) fn note_composer_key(&self, window: &Window, cx: &App) {
        if self.composer.text.focus_handle(cx).is_focused(window) {
            ApprovalKeys::note_typed();
        }
    }

    /// Focus a new request's Allow, unless the person was typing in the composer.
    pub(super) fn focus_approval(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.tool_approval_shown();
        let View::Code(view) = &mut self.view else {
            return;
        };
        let keys = &mut view.dock.keys;
        if view.dock.permissions.keep_focus {
            keys.settle();
            return;
        }
        if !shown {
            return;
        }
        let Some(typing) = keys.take_due() else {
            return;
        };
        view.dock.reason.update(cx, |state, cx| state.set_value("", window, cx));
        if typing {
            return;
        }
        let target = keys.allow.clone();
        window.defer(cx, move |window, cx| window.focus(&target, cx));
    }

    /// Where a key goes, for the card.
    fn approval_focus(&self, window: &Window, cx: &App) -> Option<Focus> {
        let View::Code(view) = &self.view else {
            return None;
        };
        let dock = &view.dock;
        let reason = dock.reason.read(cx);
        Some(if dock.keys.allow.is_focused(window) {
            Focus::Allow
        } else if reason.focus_handle(cx).is_focused(window) {
            Focus::Reason {
                empty: reason.value().is_empty(),
            }
        } else if dock.keys.card.is_focused(window) || self.focus.is_focused(window) || window.focused(cx).is_none() {
            Focus::Card
        } else {
            Focus::Field
        })
    }

    /// A plain key while a tool approval shows: Enter allows once; Esc answers nothing. True when the card took the key.
    pub(super) fn approval_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.tool_approval_shown() {
            return false;
        }
        let Some(focus) = self.approval_focus(window, cx) else {
            return false;
        };
        let View::Code(view) = &self.view else {
            return false;
        };
        let menu_open = view.dock.menu == Some(Menu::Always);
        let arming = view.dock.keys.arming(Instant::now());
        let Some(answer) = answer_key(key, focus, arming, menu_open) else {
            return false;
        };
        match answer {
            KeyAnswer::Allow => self.answer(Decision::Allow, None, None, None, cx),
            KeyAnswer::CloseReason => self.close_deny_reason(window, cx),
            KeyAnswer::ClearReason => {
                let reason = view.dock.reason.clone();
                reason.update(cx, |state, cx| state.set_value("", window, cx));
            }
            KeyAnswer::CloseMenu => self.close_dock_menu(cx),
            KeyAnswer::Nothing => {}
        }
        true
    }

    /// Whether Esc stops the turn: never while a tool approval shows, which has Esc of its own.
    pub(super) fn esc_stops_turn(&self) -> bool {
        (self.chat_turns.asking.is_some() || self.code_running()) && !self.tool_approval_shown()
    }
}

#[cfg(test)]
#[path = "escape_tests.rs"]
mod escape_tests;
