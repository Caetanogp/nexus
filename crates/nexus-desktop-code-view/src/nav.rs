//! Moving through a Code session by keys, as the "Session navigation" design's Phase 2 has it: Mod+Alt+Up and Down step
//! from prompt to prompt, Mod+Home goes to the top of the session and Mod+End back to its latest. The stops are the
//! minimap's dots (the app's `code_view.rs` `minimap_rows`), so the keys and the rail agree. The prompt reached sits at the top
//! of the list and lights for a moment, as a message search hit does (the app's `code_jump.rs`).
//!
//! A step back from the first prompt loaded reads the page before, and finishes once it lands. The top reads every
//! older page first, with "Loading earlier…" over the list.
//!
//! The keys are the app's `key_bindings.rs`, which a person may change, and its `session_keys.rs` hands them to the open view. A
//! text box uses all four itself (its caret, or a cursor added above and below), so they act only while the message
//! box is not focused.

use std::time::{Duration, Instant};

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_desktop_ui::palette::Palette;

actions!(workspace, [PreviousPrompt, NextPrompt, SessionTop, SessionLatest]);

/// How long a move waits on an older page that does not come (a read that failed) before it gives up.
const WAIT_LIMIT: Duration = Duration::from_secs(15);

/// What waits on an older page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    /// A step of this many prompts, counted from where the list is once the page lands.
    Step(isize),
    /// The top: every older page, then the first block.
    Top,
}

#[derive(Debug, Clone, Copy)]
struct Waiting {
    to: Move,
    /// The session's first event when the page before it was asked for: the page landed once it moves.
    asked: Option<i64>,
    since: Instant,
}

/// The open session's keys: the move waiting on an older page, if any. It goes with the view.
#[derive(Default)]
pub struct CodeNav {
    waiting: Option<Waiting>,
}

impl CodeNav {
    /// Mod+Home is reading the older pages: "Loading earlier…" shows over the list.
    pub fn loading_top(&self) -> bool {
        self.waiting.is_some_and(|waiting| waiting.to == Move::Top)
    }
}

/// What a move asks of the window once the view moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing changed.
    Stay,
    /// The list moved.
    Moved,
    /// The list moved to the prompt at this item: light it.
    Reached(usize),
    /// Read the page before the first event shown; the move goes on when it lands.
    ReadOlder,
}

/// The stop to land on from the list's top item, by `delta`: back (negative) through the stops before `top`, on
/// (positive) through the ones after it. A stop at `top` is where the reader is, so it is neither. None past either end.
pub fn next_stop(stops: &[usize], top: usize, delta: isize) -> Option<usize> {
    match delta {
        0 => None,
        back if back < 0 => {
            let before = stops.partition_point(|&stop| stop < top);
            before.checked_sub(back.unsigned_abs()).map(|at| stops[at])
        }
        on => {
            let after = stops.partition_point(|&stop| stop <= top);
            stops.get(after + on.unsigned_abs() - 1).copied()
        }
    }
}

/// "Loading earlier…", over the top of the list while Mod+Home reads the older pages.
pub fn loading_earlier(palette: Palette) -> impl IntoElement {
    h_flex()
        .absolute()
        .top(px(12.))
        .left_0()
        .right_0()
        .justify_center()
        .child(
            div()
                .id("code-loading-earlier")
                .px(px(12.))
                .py(px(6.))
                .rounded_full()
                .bg(palette.pop)
                .border_1()
                .border_color(palette.border)
                .shadow_md()
                .text_size(px(13.))
                .text_color(palette.muted)
                .child("Loading earlier…"),
        )
}

/// What the keys ask of the open session's view: its list, its stops and its pages. The app's `CodeView` implements it;
/// the moves are this trait's own methods.
pub trait NavView {
    /// The view's move waiting on an older page.
    fn nav(&mut self) -> &mut CodeNav;
    /// The transcript's list.
    fn list(&self) -> &ListState;
    /// The prompts the keys stop at, as list items in order.
    fn prompt_stops(&self) -> Vec<usize>;
    /// Older events exist before the first one shown.
    fn more(&self) -> bool;
    /// The first event shown.
    fn start(&self) -> Option<i64>;
    /// A transcript read is running.
    fn reading(&self) -> bool;
    /// The `start` the page before was last asked for.
    fn asked_before(&mut self) -> &mut Option<i64>;
    /// The reader is at the end again: nothing is new (`scrollback.rs`).
    fn caught_up(&mut self);

    /// Step `delta` prompts from the list's top item. With none that way and older pages to read, the page before is
    /// read and the step goes on once it lands.
    fn step_prompt(&mut self, delta: isize) -> Outcome {
        self.nav().waiting = None;
        let top = self.list().logical_scroll_top().item_ix;
        match next_stop(&self.prompt_stops(), top, delta) {
            Some(ix) => reach(self, ix),
            None if delta < 0 && self.more() => wait_for_older(self, Move::Step(delta)),
            None => Outcome::Stay,
        }
    }

    /// The top of the session: its first block, once every older page is read.
    fn go_top(&mut self) -> Outcome {
        if self.more() {
            return wait_for_older(self, Move::Top);
        }
        self.nav().waiting = None;
        self.list().pause_following_tail();
        self.list().scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        Outcome::Moved
    }

    /// The end of the session, and the list follows it again.
    fn go_latest(&mut self) -> Outcome {
        self.nav().waiting = None;
        self.list().set_follow_mode(FollowMode::Tail);
        self.caught_up();
        Outcome::Moved
    }

    /// The prompt at item `ix`, as a click on the pinned prompt asks (`scrollback.rs`).
    fn go_prompt(&mut self, ix: usize) -> Outcome {
        self.nav().waiting = None;
        reach(self, ix)
    }

    /// A read of the session landed: the move that waited on an older page goes on.
    fn nav_landed(&mut self) -> Outcome {
        let Some(waiting) = self.nav().waiting else {
            return Outcome::Stay;
        };
        if self.more() && self.start() == waiting.asked {
            // Not the page asked for: a newer read, or the page is still on its way.
            if !self.reading() && waiting.since.elapsed() >= WAIT_LIMIT {
                log::warn!(
                    "the page before event {:?} did not come: the session key gives up",
                    waiting.asked
                );
                self.nav().waiting = None;
                return Outcome::Moved;
            }
            return Outcome::Stay;
        }
        match waiting.to {
            Move::Top => self.go_top(),
            Move::Step(delta) => self.step_prompt(delta),
        }
    }
}

/// The prompt at item `ix` at the top of `view`'s list. The list stops following its end.
fn reach<V: NavView + ?Sized>(view: &mut V, ix: usize) -> Outcome {
    view.list().pause_following_tail();
    // At the top, not only in view: the next step counts from it.
    view.list().scroll_to(ListOffset {
        item_ix: ix,
        offset_in_item: px(0.),
    });
    Outcome::Reached(ix)
}

/// Keep `to` for when the page before lands, and ask for it.
fn wait_for_older<V: NavView + ?Sized>(view: &mut V, to: Move) -> Outcome {
    // A page asked for before whose read is over and left the start where it was did not come: ask again.
    let asked = view.start();
    if !view.reading() && *view.asked_before() == asked {
        *view.asked_before() = None;
    }
    view.nav().waiting = Some(Waiting {
        to,
        asked,
        since: Instant::now(),
    });
    Outcome::ReadOlder
}

#[cfg(test)]
#[path = "nav_tests.rs"]
mod tests;
