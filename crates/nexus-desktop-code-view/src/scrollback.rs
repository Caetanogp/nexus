//! What a Code session's transcript shows while the reader is scrolled up from its end: the jump-to-latest button
//! counts the blocks that arrived since the reader left the end ("3 new"). No prompt is pinned over the transcript:
//! the minimap's dots say where the prompts are.
//!
//! The count follows the session's reads (the app's `CodeView::set`): the first read after the reader left the end
//! notes the last event they saw, and every block that starts after it is new. Back at the end, the count is gone.

use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_desktop_sessions::code::Block;
use nexus_desktop_ui::palette::Palette;

/// The blocks that arrived while the reader was scrolled up. It goes with the view.
#[derive(Debug, Default)]
pub struct Scrollback {
    /// The session's last event when a read first found the reader away from the end.
    seen: Option<i64>,
    /// How many top-level blocks start after it.
    unseen: usize,
}

impl Scrollback {
    /// The count on the jump-to-latest button: 0 shows the plain arrow.
    pub fn unseen(&self) -> usize {
        self.unseen
    }

    /// The reader is at the end again: nothing is new.
    pub fn caught_up(&mut self) {
        self.seen = None;
        self.unseen = 0;
    }

    /// A read of the session landed. `away`: the list does not follow its end; `before`: the last event shown until
    /// this read; `blocks` and `starts`: what shows now.
    pub fn landed(&mut self, away: bool, before: i64, blocks: &[Block], starts: &[i64]) {
        if !away {
            self.caught_up();
            return;
        }
        let seen = *self.seen.get_or_insert(before);
        self.unseen = new_blocks(blocks, starts, seen);
    }
}

/// The top-level blocks that start after event `seen`. A sub-agent's rows are in its own count, folded under its row.
pub fn new_blocks(blocks: &[Block], starts: &[i64], seen: i64) -> usize {
    blocks
        .iter()
        .zip(starts)
        .filter(|(block, start)| **start > seen && block.path().is_empty())
        .count()
}

/// The jump-to-latest button's face: the arrow, and "N new" beside it when blocks arrived while scrolled up.
pub fn jump_face(button: Stateful<Div>, unseen: usize, palette: Palette) -> Stateful<Div> {
    button
        .debug_selector(|| "jump-to-latest-button".into())
        .when(unseen > 0, |button| {
            button
                .w_auto()
                .px(px(12.))
                .gap(px(6.))
                .text_size(px(13.))
                .text_color(palette.foreground)
                .child(new_label(unseen))
        })
}

/// "3 new".
pub fn new_label(unseen: usize) -> String {
    format!("{unseen} new")
}

#[cfg(test)]
#[path = "scrollback_tests.rs"]
mod tests;
