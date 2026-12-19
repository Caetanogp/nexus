//! The Enter that a blocked first send refuses leaves the draft as it was typed, caret included.

use gpui_kit::component::input::{Position, TextareaState};
use gpui_kit::*;

/// The position after the last character of `text`.
fn end_of(text: &str) -> Position {
    Position {
        line: text.matches('\n').count() as u32,
        character: text.rsplit('\n').next().unwrap_or("").chars().count() as u32,
    }
}

/// The Enter that tried to send is not part of the draft: take it out, and keep the caret after the text, so the
/// next character types where the person was typing.
pub(super) fn drop_refused_enter(text: &Entity<TextareaState>, window: &mut Window, cx: &mut App) {
    let typed = text.read(cx).value().to_string();
    let Some(kept) = typed.strip_suffix('\n') else { return };
    let end = end_of(kept);
    let kept = kept.to_string();
    text.update(cx, |state, cx| {
        state.set_value(kept, window, cx);
        state.set_cursor_position(end, window, cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Workspace;
    use crate::workspace::{Auth, View};
    use core::prelude::v1::test;

    #[test]
    fn the_end_of_a_text_is_its_last_line() {
        let at = |text| {
            let end = end_of(text);
            (end.line, end.character)
        };
        assert_eq!(at("say hello"), (0, 9));
        assert_eq!(at("one\ntwo é"), (1, 5));
        assert_eq!(at(""), (0, 0));
    }

    /// Enter on a blocked send takes its newline out; the next character lands after the text, not before it.
    #[gpui_kit::test]
    fn a_character_typed_after_the_refused_enter_lands_at_the_end(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (gateway, _gateway_events) = crate::gateway::Gateway::start();
        let (_send, events) = futures::channel::mpsc::unbounded();
        let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
        let (workspace, cx) = cx.add_window_view(|window, cx| {
            let mut workspace = Workspace::with_machine_source(
                std::sync::Arc::new(gateway),
                events,
                arrivals,
                false,
                crate::workspace::machine_source::MachineSource::isolated(),
                window,
                cx,
            );
            workspace._code_poll = Task::ready(());
            workspace
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.auth = Auth::SignedIn;
            workspace.view = View::NewCode;
            workspace.composer.text.update(cx, |text, cx| text.focus(window, cx));
        });
        cx.run_until_parked();
        // The text and the caret as Enter leaves them: the newline is in, the caret after it.
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.composer.text.update(cx, |text, cx| {
                text.set_value("say hello\n", window, cx);
                text.set_cursor_position(end_of("say hello\n"), window, cx);
            });
            drop_refused_enter(&workspace.composer.text, window, cx);
        });
        cx.run_until_parked();
        cx.simulate_input("!");
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.composer.text.read(cx).value().as_ref(), "say hello!");
        });
    }
}
