//! An agent's request to run a Confirm-tier app action (delete a session), shown as a card over the composer of the
//! session that asked. The app's `action_card.rs` draws it and sends the answers.

use gpui_kit::*;

/// The card's state: the request it shows, its focus, and whether an answer is on its way.
pub struct ActionCard {
    /// The request the card shows, by id.
    pub request: Option<String>,
    pub focus: FocusHandle,
    pub sending: bool,
}

impl ActionCard {
    pub fn new(cx: &mut App) -> Self {
        Self {
            request: None,
            focus: cx.focus_handle(),
            sending: false,
        }
    }

    /// Shows `request`, the open session's oldest: a new one takes the focus when `take_focus`. Answers true when the
    /// card held the focus and has nothing left to show, so the composer should get it back.
    pub fn follow(&mut self, request: Option<String>, take_focus: bool, window: &mut Window, cx: &mut App) -> bool {
        if self.request == request {
            return false;
        }
        let restore_focus = request.is_none() && self.focus.contains_focused(window, cx);
        self.request = request;
        self.sending = false;
        if self.request.is_some() && take_focus {
            self.focus.focus(window, cx);
        }
        restore_focus
    }

    /// Marks an answer as on its way; false when one already is.
    pub fn send(&mut self) -> bool {
        !std::mem::replace(&mut self.sending, true)
    }

    /// The answer to `request` came back: the card takes answers again.
    pub fn sent(&mut self, request: &str) {
        if self.request.as_deref() == Some(request) {
            self.sending = false;
        }
    }
}
