//! A settled message (not the streaming answer) drawn in a view of its own, cached at the height it last laid out to.
//!
//! The chat's list lays out every message on screen each frame (`list` in GPUI). While an answer streams, that was
//! every message above it, once per token: about 1 ms a message in a debug build. A settled message does not change
//! with a token, so the transcript draws it through this view, cached (`Entity::cached`): a token frame where the
//! message keeps its place and size reuses what it painted.
//!
//! A cached view needs its size up front. The row keeps the height its message laid out to, with the list's width
//! and the message's shape (`ChatList::shape_key`) then. When either differs, or before the first layout, the
//! transcript draws the row uncached, which measures it again (`ChatTranscript::render_item`).
//!
//! The row draws again whenever the transcript does for anything but a streamed token: the transcript notifies its
//! rows then (`ChatTranscript::notify_rows`). What the message itself animates or hovers notifies the row directly.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::Workspace;
use crate::palette::Palette;

/// The height a message laid out to, and what it was laid out for.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Measured {
    /// The list's width then (`ChatTranscript`'s width probe).
    width: Pixels,
    /// The message's shape then (`ChatList::shape_key`).
    shape: u64,
    height: Pixels,
}

/// Where a message's measure goes.
type MeasureCell = Rc<Cell<Option<Measured>>>;

pub(super) struct SettledRow {
    workspace: WeakEntity<Workspace>,
    /// The message's id: its place in the list can move.
    id: usize,
    measured: MeasureCell,
    /// The list's width, as the transcript saw it this frame.
    width: Rc<Cell<Pixels>>,
}

impl SettledRow {
    pub(super) fn new(workspace: WeakEntity<Workspace>, id: usize, width: Rc<Cell<Pixels>>) -> SettledRow {
        SettledRow {
            workspace,
            id,
            measured: Rc::default(),
            width,
        }
    }

    /// The height to draw the row at, cached, when its last measure still holds for this width and shape.
    pub(super) fn height_for(&self, width: Pixels, shape: u64) -> Option<Pixels> {
        self.measured
            .get()
            .filter(|measured| measured.width == width && measured.shape == shape)
            .map(|measured| measured.height)
    }
}

/// Wrap a message's element so its laid-out height lands in `cell`, for this width and shape. A height that changed
/// asks for one more frame, so the list and the cached row take the new one.
fn measured(element: AnyElement, cell: MeasureCell, width: Pixels, shape: u64) -> AnyElement {
    div()
        .w_full()
        .relative()
        .child(element)
        .child(
            canvas(
                move |bounds, window, _| {
                    let next = Measured {
                        width,
                        shape,
                        height: bounds.size.height,
                    };
                    let before = cell.replace(Some(next));
                    if before.is_some_and(|before| before.height != next.height && before.shape == shape) {
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .into_any_element()
}

/// The element a list item shows for this row: the cached view at its height. It reuses its frame while the
/// transcript around it draws again (`reuse_in_parent_draw`, a Nexus patch to GPUI, `vendor/README.md`): the
/// transcript draws again on every token, and GPUI otherwise draws every view inside a redrawn one again.
pub(super) fn cached(row: &Entity<SettledRow>, height: Pixels) -> AnyElement {
    let mut style = StyleRefinement::default();
    style.size.width = Some(relative(1.).into());
    style.size.height = Some(height.into());
    row.clone().cached(style).reuse_in_parent_draw().into_any_element()
}

impl Render for SettledRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        super::super::pane::drawn::record(super::super::pane::Region::SettledRow);
        let Some(workspace) = self.workspace.upgrade() else {
            return div().into_any_element();
        };
        let entries = workspace.read(cx).open_chat.entries_entity().clone();
        let id = self.id;
        let (width, cell) = (self.width.get(), self.measured.clone());
        entries.update(cx, |entries, cx| {
            workspace.update(cx, |workspace, cx| {
                let list = entries.list();
                let Some(ix) = list.iter().position(|entry| entry.id == id) else {
                    return div().into_any_element();
                };
                let shape = workspace.chat_list.shape_key(ix).unwrap_or_default();
                let palette = Palette::for_choice(workspace.theme, window.appearance());
                let element = workspace.render_chat_item(ix, list, palette, window, cx);
                measured(element, cell, width, shape)
            })
        })
    }
}
