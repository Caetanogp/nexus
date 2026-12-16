//! The pending linked-session decision's card, before other dock questions. The app's `session_start.rs` follows the
//! open session's start choices into it and draws it.

use crate::action_card::ActionCard;
use gpui_kit::*;

/// What the session-start card keeps between frames: the request it shows, its focus, and what the person opened.
pub struct StartCard {
    pub answer: ActionCard,
    pub details: bool,
    pub options: bool,
    pub problem: Option<SharedString>,
}

impl StartCard {
    pub fn new(cx: &mut App) -> Self {
        Self {
            answer: ActionCard::new(cx),
            details: false,
            options: false,
            problem: None,
        }
    }
}
