//! The pending linked-session decision's card, before other dock questions. The app's `session_start.rs` follows the
//! open session's start choices into it and draws it.

use gpui_kit::*;

/// What the session-start card keeps between frames: the request it shows, its focus, and what the person opened.
pub struct StartCard {
    /// The start choice the card shows, by id.
    pub request: Option<String>,
    pub focus: FocusHandle,
    pub sending: bool,
    pub details: bool,
    pub options: bool,
    pub problem: Option<SharedString>,
}

impl StartCard {
    pub fn new(cx: &mut App) -> Self {
        Self {
            request: None,
            focus: cx.focus_handle(),
            sending: false,
            details: false,
            options: false,
            problem: None,
        }
    }
}
