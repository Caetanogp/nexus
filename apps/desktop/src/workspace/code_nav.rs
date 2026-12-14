//! Moving through a Code session by keys: Mod+Alt+Up and Down step from prompt to prompt, Mod+Home goes to the top of
//! the session and Mod+End back to its latest. The moves are in the code-view crate (`nexus_desktop_code_view::nav`);
//! the app's view answers its [`NavView`] and picks the stops: the minimap's dots, so the keys and the rail agree.

use nexus_desktop_code_view::nav::NavView;
pub(super) use nexus_desktop_code_view::nav::{
    CodeNav, NextPrompt, Outcome, PreviousPrompt, SessionLatest, SessionTop, loading_earlier,
};

use super::code_view::{CodeView, focused_minimap_rows, minimap_rows};

/// The prompts the keys stop at, as list items in order: the minimap's dots, the person's own messages (in a
/// sub-agent's view, the lead's messages to it). A message's version not shown takes no room, so it is no stop.
pub(super) fn prompt_stops(view: &CodeView) -> Vec<usize> {
    let rows = match view.focus {
        Some(_) => focused_minimap_rows(view),
        None => minimap_rows(&view.blocks),
    };
    rows.into_iter()
        .filter(|row| row.user && !view.versions.row(row.item).hidden)
        .map(|row| row.item)
        .collect()
}

impl NavView for CodeView {
    fn nav(&mut self) -> &mut CodeNav {
        &mut self.nav
    }

    fn list(&self) -> &gpui_kit::ListState {
        &self.list
    }

    fn prompt_stops(&self) -> Vec<usize> {
        prompt_stops(self)
    }

    fn more(&self) -> bool {
        self.more
    }

    fn start(&self) -> Option<i64> {
        self.start
    }

    fn reading(&self) -> bool {
        self.reading.is_some()
    }

    fn asked_before(&mut self) -> &mut Option<i64> {
        &mut self.asked_before
    }

    fn caught_up(&mut self) {
        self.scrollback.caught_up();
    }
}

#[cfg(test)]
#[path = "code_nav_tests.rs"]
pub(super) mod tests;
