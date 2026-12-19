//! Dragging a project or section in the sidebar to give the list the person's own order. A project's head lifts into a raised
//! copy under the pointer, and its place dims. Over another project, a line shows where it lands: above it with the
//! pointer on its head's upper half, below it anywhere else. Pinned projects stay above the others, so a project
//! lands only among the ones pinned as it is. The order keeps (`workspace/project_groups.rs`) and `project_list::arrange` reads
//! it.
//!
//! What the drag is over is [`ProjectDragState`], a plain state with no UI. This file draws it; the app's `project_drag.rs` tells it
//! what the pointer does. A session drag (`session_drag.rs`) and a project drag never go on at once: each one's lift ends the
//! other's.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::folder_motion::Transition;
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;

use crate::rows::{ROW, ROW_TEXT};

/// How far the dragged project's place dims: still there, so the list does not jump while the drag goes on.
pub const LIFTED: f32 = 0.4;

/// Where a project sits in the list, for a project dropped on it.
#[derive(Clone)]
pub struct ProjectSlot {
    /// The project's key (`project_list::Entry::key`), and whether it is pinned.
    pub key: String,
    pub pinned: bool,
    /// Every project's key, in the order on screen.
    pub listed: Rc<[String]>,
    /// The new design's one list (`project_groups::mixed`): `listed` holds the sections and projects together, and a
    /// project or section lands anywhere in it, pinned or not.
    pub mixed: bool,
}

/// Where a dropped project lands: before the project `key`, or `after` it.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub key: String,
    pub after: bool,
}

/// The project being dragged.
#[derive(Debug, Clone, PartialEq)]
struct Lifted {
    key: String,
    pinned: bool,
}

/// The sidebar's project drag: the lifted project, the spot it would land at, and its place's dimming.
#[derive(Default)]
pub struct ProjectDragState {
    lifted: Option<Lifted>,
    over: Option<Spot>,
    /// The lifted place's dimming, which the app draws.
    pub lift: Transition,
}

impl ProjectDragState {
    /// Project `key` was lifted.
    pub fn lift(&mut self, key: String, pinned: bool) {
        self.lifted = Some(Lifted { key, pinned });
        self.over = None;
        self.lift = Transition::settled(0.);
        self.lift.retarget(1., motion::UI);
    }

    /// The pointer moved, `inside` the project `slot` or out of it, on the half that lands `after` it or before it.
    /// Only the same kind of group, pinned as the lifted one is, takes it (any group in the new design's one list); never
    /// the lifted one itself. True when the spot
    /// changed. GPUI tells every project of each move, so leaving one never clears another's spot.
    pub fn moved(&mut self, slot: &ProjectSlot, inside: bool, after: bool) -> bool {
        let Some(lifted) = &self.lifted else {
            return false;
        };
        let same_kind = slot.key.starts_with("section:") == lifted.key.starts_with("section:");
        let alike = slot.mixed || (same_kind && slot.pinned == lifted.pinned);
        let takes = inside && alike && slot.key != lifted.key;
        let next = if takes {
            Some(Spot {
                key: slot.key.clone(),
                after,
            })
        } else if self.over.as_ref().is_some_and(|spot| spot.key == slot.key) {
            None
        } else {
            return false;
        };
        if next == self.over {
            return false;
        }
        self.over = next;
        true
    }

    /// The project was let go on `slot`: the list's new order, or None when it lands where it is or not there.
    pub fn dropped(&mut self, slot: &ProjectSlot) -> Option<Vec<String>> {
        let lifted = self.lifted.take()?;
        let spot = self.over.take().filter(|spot| spot.key == slot.key)?;
        let listed: Vec<&str> = slot.listed.iter().map(String::as_str).collect();
        crate::session_order::moved_all(&listed, &[lifted.key.as_str()], &spot.key, spot.after)
    }

    /// Where the lifted project would land now.
    #[cfg(any(test, feature = "test-support"))]
    pub fn over(&self) -> Option<&Spot> {
        self.over.as_ref()
    }

    /// Whether a project is lifted.
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_lifted(&self) -> bool {
        self.lifted.is_some()
    }

    /// Ends the drag with nothing landed. True when one went on.
    pub fn cancel(&mut self) -> bool {
        self.over = None;
        self.lifted.take().is_some()
    }

    /// The dragged project's key, while GPUI still has the drag. A drag let go outside every project ends with no
    /// event: GPUI only stops it.
    pub fn dragging(&self, cx: &App) -> Option<&str> {
        self.lifted
            .as_ref()
            .filter(|_| cx.has_active_drag())
            .map(|lifted| lifted.key.as_str())
    }

    /// Where project `key` draws the line: over its top edge (false), under its bottom one (true), or not at all.
    pub fn line(&self, key: &str, cx: &App) -> Option<bool> {
        self.dragging(cx)?;
        self.over.as_ref().filter(|spot| spot.key == key).map(|spot| spot.after)
    }
}

/// The raised copy of a project's head drawn under the pointer.
#[derive(Clone)]
pub struct ProjectDrag {
    pub key: String,
    pub pinned: bool,
    pub name: SharedString,
    pub palette: Palette,
}

impl Render for ProjectDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        h_flex()
            .id("project-drag-ghost")
            .w(px(248.))
            .h(px(ROW))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(palette.border)
            .bg(palette.raised)
            .shadow_md()
            .text_size(px(ROW_TEXT))
            .text_color(palette.foreground)
            .child(glyph(Lucide::GripVertical, palette.faint).size(px(14.)))
            .child(div().flex_1().min_w(px(0.)).truncate().child(self.name.clone()))
            .when(self.pinned, |ghost| ghost.child(glyph(Lucide::Pin, palette.faint)))
            // It lifts off the list as a session's row does (`session_drag.rs`).
            .with_animation(
                "project-drag-lift",
                Animation::new(motion::UI).with_easing(motion::ease_out),
                |ghost, delta| ghost.opacity(0.7 + 0.3 * delta).mt(px(2. * (1. - delta))),
            )
    }
}

/// The line where a dropped project lands: over the block's top edge, or under its bottom one.
pub fn drop_line(key: &str, after: bool, palette: Palette) -> impl IntoElement {
    div()
        .absolute()
        .left(px(8.))
        .right(px(8.))
        .h(px(2.))
        .when(after, |line| line.bottom(px(-1.)))
        .when(!after, |line| line.top(px(-1.)))
        .rounded_full()
        .bg(palette.primary)
        .with_animation(
            SharedString::from(format!("project-drop-line-{key}-{after}")),
            Animation::new(motion::UI).with_easing(motion::ease_out),
            |line, delta| line.opacity(delta).mr(relative(1. - delta)),
        )
}

#[cfg(test)]
#[path = "project_drag_tests.rs"]
mod tests;
