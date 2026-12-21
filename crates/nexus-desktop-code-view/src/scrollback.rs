//! What a Code session's transcript shows while the reader is scrolled up from its end, as the "Session navigation"
//! design's Phase 2 has it: the prompt the visible part answers stays pinned under the session's header (a click goes
//! back to it) when the person turned that on in Settings, and the jump-to-latest button counts the blocks that arrived since the reader left the end ("3 new").
//!
//! The pinned prompt is the last of the minimap's dots at or above the list's top item (`code_nav.rs`'s
//! `prompt_stops`), drawn as the person's message bubble is, on one line. The count follows the session's reads
//! (the app's `CodeView::set`): the first read after the reader left the end notes the last event they saw, and every block that
//! starts after it is new. Back at the end, the count is gone.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_desktop_sessions::code::Block;
use nexus_desktop_ui::glass::FloatingGround;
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

/// The prompt to pin, as a list item: the last stop at or above the list's top, once no part of it shows. `height`: the
/// prompt row's measured height, when it is the list's top item. A prompt row still partly in view, or not yet
/// measured, does not pin: the pin would repeat the message the reader still sees.
pub fn pinned_stop(stops: &[usize], top: ListOffset, height: impl FnOnce(usize) -> Option<Pixels>) -> Option<usize> {
    let at = stops.partition_point(|&stop| stop <= top.item_ix).checked_sub(1)?;
    let stop = stops[at];
    if stop < top.item_ix {
        return Some(stop);
    }
    height(stop)
        .is_some_and(|height| top.offset_in_item >= height)
        .then_some(stop)
}

/// A prompt on one line: its first line that is not a quote (stacked replies), its spaces collapsed. None for a block
/// that is not the person's message (the lead's message in a sub-agent's view) or a message with no words.
pub fn prompt_line(block: &Block) -> Option<String> {
    // Only the person's own message pins: another session's would read as theirs in the person's bubble.
    let Block::User { text, from: None, .. } = block.inner() else {
        return None;
    };
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('>'))?;
    Some(line.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The pin's corner.
const PIN_RADIUS: f32 = 12.;
/// The group the pin's tint reads its hover from.
const PIN_GROUP: &str = "code-pinned-prompt";

/// The pinned prompt: the person's bubble, on one line, at the right of the column, under the session's header.
///
/// The bubble's own fill is ink at a low alpha, so on its own the transcript under the pin read through it, sharp. The
/// pin floats over the transcript, so it lies on the floating ground the reply box and the menus use
/// (`glass::FloatingGround`): solid on an opaque window, a backdrop blur at the Transparency setting's Blur on Frost
/// and Glass. The bubble's tint lies over that ground, so the pin still reads as the person's message.
pub fn render_pinned(line: String, palette: Palette) -> Stateful<Div> {
    div()
        .id("code-pinned-prompt")
        .debug_selector(|| "code-pinned-prompt".into())
        .group(PIN_GROUP)
        .relative()
        .max_w(relative(0.8))
        .min_w(px(0.))
        .px(px(14.))
        .py(px(6.))
        .rounded(px(PIN_RADIUS))
        .border_1()
        .border_color(palette.border)
        .shadow_md()
        .floating_ground(PIN_RADIUS, palette.menu, true, &palette)
        .child(
            div()
                .debug_selector(|| "code-pinned-tint".into())
                .absolute()
                .inset_0()
                .rounded(px(PIN_RADIUS - 1.))
                .bg(palette.bubble)
                .group_hover(PIN_GROUP, |style| style.bg(palette.hover)),
        )
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(palette.foreground)
        .truncate()
        .cursor_pointer()
        .active(|style| style.opacity(0.8))
        .child(line)
}

/// `pin` placed under the header, in the transcript's column.
pub fn pinned_row(pin: impl IntoElement, column: f32) -> impl IntoElement {
    div().absolute().top(px(8.)).left_0().right_0().child(
        h_flex()
            .w_full()
            .max_w(px(column))
            .mx_auto()
            .px(px(24.))
            .justify_end()
            .child(pin),
    )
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
