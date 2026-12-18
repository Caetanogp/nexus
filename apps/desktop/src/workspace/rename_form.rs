//! The title field while a session, chat or bot is renamed in place: a Code session's row or its top bar title, a
//! chat's row, a bot's row, or the open chat's title. The field is its own view (`RenameForm`). It owns its input and tells the window
//! with a `RenameEvent`. The window holds one `RenameSlot` with what is renamed, the form and the subscription, so
//! only one title is ever being renamed. Enter submits the trimmed title; leaving the field cancels.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Workspace;

/// What a rename changes.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum RenameTarget {
    /// A Code session, in its sidebar row or (`in_title`) in the top bar's title.
    Session { id: String, in_title: bool },
    /// A chat's sidebar row.
    ChatRow(String),
    /// A bot's sidebar row, by the bot's id (`sidebar_bot_menu.rs`).
    BotRow(String),
    /// The open chat's title in the top bar.
    ChatTitle,
}

impl RenameTarget {
    /// A sidebar row or a Code session's title: these return focus to the session's anchor.
    pub(super) fn is_row(&self) -> bool {
        !matches!(self, Self::ChatTitle)
    }
}

/// What the form asks of its window.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum RenameEvent {
    /// Enter, with the trimmed title. It may be empty, and then nothing is renamed.
    Submit { title: String },
    /// The field lost focus.
    Cancel,
}

impl EventEmitter<RenameEvent> for RenameForm {}

/// The title field.
pub(super) struct RenameForm {
    input: Entity<InputState>,
    _input_events: Subscription,
}

impl RenameForm {
    /// A focused field holding `title`, with the caret at its end and in view.
    fn new(title: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(title, window, cx);
            // `set_value` puts the caret at the end but shows the start, so a title wider than the field hid the
            // caret. Show the end: the field clamps the offset to its text, so a short title does not move.
            state.set_scroll_offset(point(px(f32::MIN), px(0.)), cx);
            state
        });
        let input_events = cx.subscribe(&input, |_, state, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => {
                let title = state.read(cx).value().trim().to_string();
                cx.emit(RenameEvent::Submit { title });
            }
            InputEvent::Blur => cx.emit(RenameEvent::Cancel),
            _ => {}
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        Self {
            input,
            _input_events: input_events,
        }
    }

    #[cfg(test)]
    pub(super) fn input(&self) -> &Entity<InputState> {
        &self.input
    }
}

impl Render for RenameForm {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Input::new(&self.input).appearance(false)
    }
}

/// The one rename open in a window: what it renames, its form, and the window's hold on the form's events.
pub(super) struct RenameSlot {
    pub(super) target: RenameTarget,
    pub(super) form: Entity<RenameForm>,
    _events: Subscription,
}

impl RenameSlot {
    /// A form on `title` for `target`, whose events reach `on_rename_event`.
    pub(super) fn open(target: RenameTarget, title: String, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let form = cx.new(|cx| RenameForm::new(title, window, cx));
        let events = cx.subscribe_in(&form, window, |this, form, event: &RenameEvent, window, cx| {
            this.on_rename_event(form, event.clone(), window, cx)
        });
        Self {
            target,
            form,
            _events: events,
        }
    }

    /// The form when it renames a Code session's row (`in_title` false) or title (`in_title` true).
    pub(super) fn session(&self, id: &str, in_title: bool) -> Option<&Entity<RenameForm>> {
        match &self.target {
            RenameTarget::Session {
                id: open,
                in_title: title,
            } if open == id && *title == in_title => Some(&self.form),
            _ => None,
        }
    }

    /// The form when it renames chat `id`'s row.
    pub(super) fn chat_row(&self, id: &str) -> Option<&Entity<RenameForm>> {
        match &self.target {
            RenameTarget::ChatRow(open) if open == id => Some(&self.form),
            _ => None,
        }
    }

    /// The form when it renames bot `id`'s row.
    pub(super) fn bot_row(&self, id: &str) -> Option<&Entity<RenameForm>> {
        match &self.target {
            RenameTarget::BotRow(open) if open == id => Some(&self.form),
            _ => None,
        }
    }

    /// The form when it renames the open chat's title.
    pub(super) fn chat_title(&self) -> Option<&Entity<RenameForm>> {
        matches!(self.target, RenameTarget::ChatTitle).then_some(&self.form)
    }
}

#[cfg(test)]
#[path = "rename_form_tests.rs"]
mod tests;
