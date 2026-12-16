//! A composer's text keys outside the session page, with the session's rules: Up and Down in an empty composer walk
//! back through what was sent (`prompt_history.rs`), and Shift+Enter continues a Markdown list or quote.

use gpui_kit::component::input::TextareaState;
use gpui_kit::{App, Entity, Window};
use nexus_desktop_models::prompt_history::{self, Caret, Walk};

/// Up (`down` false) or Down in `input`: the next of `entries` (oldest first), when the walk applies. False when the
/// key is not a step, so the text moves the caret as usual.
pub fn recall(
    input: &Entity<TextareaState>,
    down: bool,
    entries: &[String],
    walk: &mut Option<Walk>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let state = input.read(cx);
    let (text, selected) = (state.value().to_string(), state.selected_range());
    let Some(step) = prompt_history::recall(down, &text, selected, entries, walk.as_ref()) else {
        return false;
    };
    *walk = step.walk;
    let at = match step.caret {
        Caret::Start => 0,
        Caret::End => step.text.len(),
    };
    input.update(cx, |input, cx| {
        if input.value().as_ref() != step.text {
            input.set_value(step.text, window, cx);
        }
        input.set_selected_range(at..at, cx);
    });
    true
}

/// Shift+Enter in `input`: the next line of a Markdown list or quote. False when a plain newline goes.
pub fn markdown_newline(input: &Entity<TextareaState>, window: &mut Window, cx: &mut App) -> bool {
    let state = input.read(cx);
    let range = state.selected_range();
    let at = if range.is_empty() {
        state.cursor()..state.cursor()
    } else {
        range
    };
    let Some(edit) = nexus_workbench::markdown_newline::markdown_newline(&state.value(), at.start, at.end) else {
        return false;
    };
    input.update(cx, |input, cx| {
        input.set_selected_range(edit.range, cx);
        input.replace(edit.insert, window, cx);
        input.set_selected_range(edit.caret..edit.caret, cx);
    });
    true
}
