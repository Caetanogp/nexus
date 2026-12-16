//! What a Code session's transcript shows while the reader is scrolled up from its end. The count, the pin's rules and
//! its drawing are in the code-view crate (`nexus_desktop_code_view::scrollback`); the app picks the prompt to pin from
//! its view. The pin is off unless the person turns on Settings › Appearance › "Pin the prompt while scrolling"
//! (`paths::pin_prompt`).

use super::code_nav::prompt_stops;
use super::code_view::CodeView;
pub(super) use nexus_desktop_code_view::scrollback::{jump_face, pinned_row, pinned_stop, prompt_line, render_pinned};

/// The prompt pinned over the top of `view`'s list, and its item, while it scrolled out of view. None while find's bar
/// or "Loading earlier…" sits there, and while its setting is off.
pub(super) fn pinned_prompt(view: &CodeView) -> Option<(usize, String)> {
    if !crate::paths::pin_prompt() || !view.loaded || view.find.open || view.nav.loading_top() {
        return None;
    }
    let ix = pinned_stop(&prompt_stops(view), view.list.logical_scroll_top(), |ix| {
        view.list.bounds_for_item(ix).map(|bounds| bounds.size.height)
    })?;
    Some((ix, prompt_line(view.blocks.get(ix)?)?))
}

#[cfg(test)]
#[path = "code_scrollback_tests.rs"]
mod tests;
