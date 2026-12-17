//! A Code session's row leaving its place in the sidebar: deleted, archived or settled ([`Leave`]). The row starts to
//! leave on the click, before the call answers: it fades and slides left (`motion::UI_EXIT`), then its height folds
//! to nothing (`motion::COLLAPSE`), so the rows under it glide up. A deleted row also tints red. A folded row keeps a
//! slot of no height until the session list shows it gone from that place, so a slow call never shows a jump. When
//! the call fails, the slot opens again and a short red ring marks the row that stayed.
//!
//! An archive or a settle answers fast, so its call waits until the row has folded ([`leave_length`]). Otherwise the
//! list's refresh would take the row out mid-fade.
//!
//! Each frame is a plain function of the time since the row started to leave or to come back, so the row and the
//! fixed-height groups it sits in read the same height in the same frame.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::motion;
use crate::palette::Palette;

/// The fade and slide out.
const LEAVE: Duration = motion::UI_EXIT;
/// The height folding to nothing, after the fade.
const FOLD: Duration = motion::COLLAPSE;
/// The red ring around a row that came back.
const RING: Duration = Duration::from_millis(900);
/// How far left the row's content slides as it fades.
const SLIDE: f32 = 12.;
/// The red tint's strength under a leaving row.
const TINT: f32 = 0.12;
/// How long "Deleted …" stays at the foot of the window.
pub const DELETED_STAY: Duration = Duration::from_millis(5_000);

/// What the notice says once session `title` is deleted.
pub fn deleted_text(title: &str) -> String {
    format!("Deleted \u{201c}{title}\u{201d}")
}

/// What the notice says when session `title` could not be deleted.
pub fn delete_failed_text(title: &str, error: &str) -> String {
    format!("Couldn\u{2019}t delete \u{201c}{title}\u{201d}: {error}")
}

/// Why a row leaves its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    /// Deleted: it leaves every list, tinted red.
    Delete,
    /// Archived: it goes to the "Archived" list.
    Archive,
    /// Settled: it goes to the "Settled" group.
    Settle,
}

impl Leave {
    /// Whether a session that is `archived` and `settled` now has not reached where this leave takes it, so its old
    /// slot stays. A deleted one stays while it is listed at all.
    pub fn still_there(self, archived: bool, settled: bool) -> bool {
        match self {
            Leave::Delete => true,
            Leave::Archive => !archived,
            Leave::Settle => !archived && !settled,
        }
    }
}

/// How long a row takes to fade and fold away; nothing with less motion.
pub fn leave_length(reduced: bool) -> Duration {
    if reduced { Duration::ZERO } else { LEAVE + FOLD }
}

/// How to draw a row now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The row's height, as a share of its full height.
    pub height: f32,
    /// The content's opacity.
    pub content: f32,
    /// The content's offset to the left, in pixels (negative moves it left).
    pub shift: f32,
    /// The red tint's strength under the row, 0 to 1.
    pub tint: f32,
    /// The red ring's strength around the row, 0 to 1.
    pub ring: f32,
    /// Whether it still moves: the row asks for the next frame.
    pub moving: bool,
    /// Whether the row is on its way out: it takes no pointer.
    pub leaving: bool,
}

fn share(elapsed: Duration, length: Duration) -> f32 {
    (elapsed.as_secs_f32() / length.as_secs_f32()).clamp(0., 1.)
}

/// The exit curve, `cubic-bezier(0.4, 0, 1, 1)`: what leaves speeds up as it goes.
fn exit_curve(t: f32) -> f32 {
    motion::cubic_bezier(0.4, 0., 1., 1., t)
}

/// A leaving row, `elapsed` after the click. Less motion folds it at once.
pub fn leaving(elapsed: Duration, reduced: bool) -> Frame {
    if reduced {
        return Frame {
            height: 0.,
            content: 0.,
            shift: 0.,
            tint: 0.,
            ring: 0.,
            moving: false,
            leaving: true,
        };
    }
    let out = exit_curve(share(elapsed, LEAVE));
    let fold = motion::standard(share(elapsed.saturating_sub(LEAVE), FOLD));
    Frame {
        height: 1. - fold,
        content: 1. - out,
        shift: -SLIDE * out,
        tint: 1. - fold,
        ring: 0.,
        moving: elapsed < LEAVE + FOLD,
        leaving: true,
    }
}

/// A row coming back from height `from`, `elapsed` after its delete failed. Less motion shows it in place.
pub fn returning(elapsed: Duration, from: f32, reduced: bool) -> Frame {
    if reduced {
        return Frame {
            height: 1.,
            content: 1.,
            shift: 0.,
            tint: 0.,
            ring: 0.,
            moving: false,
            leaving: false,
        };
    }
    let open = motion::standard(share(elapsed, FOLD));
    let fade = motion::ease_out(share(elapsed, FOLD + LEAVE));
    Frame {
        height: from + (1. - from) * open,
        content: fade,
        shift: -SLIDE * (1. - fade),
        tint: 0.,
        ring: 1. - share(elapsed, RING),
        moving: elapsed < RING,
        leaving: false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    Leaving { since: Instant },
    Returning { since: Instant, from: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Exit {
    leave: Leave,
    motion: Motion,
}

impl Exit {
    fn frame(self, now: Instant, reduced: bool) -> Frame {
        let frame = match self.motion {
            Motion::Leaving { since } => leaving(now.saturating_duration_since(since), reduced),
            Motion::Returning { since, from } => returning(now.saturating_duration_since(since), from, reduced),
        };
        // Only a delete tints red: an archived or settled session is not lost.
        match self.leave {
            Leave::Delete => frame,
            Leave::Archive | Leave::Settle => Frame { tint: 0., ..frame },
        }
    }
}

/// The rows leaving their place in the sidebar, or coming back, by session id. One owner: a delete, an archive or a
/// settle starts a row, a failed call brings it back, and the session list's refresh forgets the ones that went.
#[derive(Default)]
pub struct RowExits {
    rows: HashMap<String, Exit>,
}

impl RowExits {
    /// Session `id`'s row starts to leave, for `leave`.
    pub fn start(&mut self, id: &str, leave: Leave, now: Instant) {
        let motion = Motion::Leaving { since: now };
        self.rows.insert(id.to_string(), Exit { leave, motion });
    }

    /// Session `id`'s call failed: its row comes back from wherever it is now.
    pub fn bring_back(&mut self, id: &str, now: Instant, reduced: bool) {
        let Some(exit) = self.rows.get(id).copied() else {
            return;
        };
        let from = exit.frame(now, reduced).height;
        let motion = Motion::Returning { since: now, from };
        self.rows.insert(id.to_string(), Exit { motion, ..exit });
    }

    /// Session `id` is back by another way (an Undo): its row shows as usual at once.
    pub fn clear(&mut self, id: &str) {
        self.rows.remove(id);
    }

    /// Keep only the rows whose session is `still_there` for its leave, and drop the ones that have come back and
    /// rest.
    pub fn forget(&mut self, still_there: impl Fn(&str, Leave) -> bool, now: Instant, reduced: bool) {
        self.rows.retain(|id, exit| {
            let frame = exit.frame(now, reduced);
            still_there(id, exit.leave) && (frame.leaving || frame.moving)
        });
    }

    /// How to draw session `id`'s row now; `None` draws it as usual.
    pub fn frame(&self, id: &str, now: Instant, reduced: bool) -> Option<Frame> {
        let frame = self.rows.get(id)?.frame(now, reduced);
        (frame.leaving || frame.moving).then_some(frame)
    }

    /// Whether session `id`'s row is on its way out, or folded: a count and a list of sessions leave it out.
    pub fn leaving(&self, id: &str) -> bool {
        self.rows
            .get(id)
            .is_some_and(|exit| matches!(exit.motion, Motion::Leaving { .. }))
    }

    /// The combined height of the rows, including captions, as leaving rows fold.
    pub fn height<'a>(&self, rows: impl IntoIterator<Item = (&'a str, f32)>, now: Instant, reduced: bool) -> f32 {
        rows.into_iter()
            .map(|(id, height)| self.frame(id, now, reduced).map_or(1., |frame| frame.height) * height)
            .sum()
    }
}

/// Draw `row` as `frame`: its slot at `frame.height`, the tint and the ring behind and around it, its content faded
/// and shifted. A leaving row takes no pointer, so a second click cannot open it or its menu.
pub fn draw(row: AnyElement, id: &str, height: f32, frame: Frame, palette: Palette, window: &mut Window) -> AnyElement {
    if frame.moving {
        window.request_animation_frame();
    }
    div()
        .id(SharedString::from(format!("row-exit-{id}")))
        .relative()
        .flex_none()
        .w_full()
        .h(px(height * frame.height))
        .when(frame.height < 1., |slot| slot.overflow_hidden())
        .when(frame.tint > 0., |slot| {
            slot.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(8.))
                    .bg(palette.destructive.opacity(TINT * frame.tint)),
            )
        })
        .child(div().relative().left(px(frame.shift)).opacity(frame.content).child(row))
        .when(frame.ring > 0., |slot| {
            slot.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(palette.destructive.opacity(frame.ring)),
            )
        })
        .when(frame.leaving, |slot| {
            slot.child(div().id("row-exit-shield").absolute().inset_0().occlude())
        })
        .into_any_element()
}

#[cfg(test)]
#[path = "row_exit_tests.rs"]
mod tests;
