//! The floating composer's room under the transcript (the overlay itself is `nexus_desktop_ui::floating_dock`).
//!
//! The composer floats over the transcript's foot, as Zeron's does: the transcript runs on under it, and the
//! composer's glass (`glass.rs`) blurs it as it scrolls past. Below and beside the box, a fade into the window's
//! color takes the lines out before they reach the window's edge.
//!
//! The dock's height changes with what it holds (a longer prompt, queued messages, an approval card), so it is
//! measured each frame. The list's last item (its tail) leaves that much room under the last message, so the end of
//! the transcript still scrolls clear of the dock.

use gpui_kit::{App, Context, IntoElement, Pixels};

use super::Workspace;
use crate::palette::Palette;
pub(super) use crate::ui::floating_dock::{DockHeight, floating_dock};

impl Workspace {
    /// The room the list's tail leaves for the dock over it.
    pub(super) fn dock_room(&self) -> Pixels {
        self.dock_height.room()
    }

    /// `dock`, over the foot of the transcript area (a `.relative()` box), with the fade under it.
    pub(super) fn floating_dock(
        &self,
        dock: impl IntoElement,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        floating_dock(dock, self.dock_height.clone(), palette, cx, |this, cx| {
            this.remeasure_tails(cx)
        })
    }

    /// The tails of the chat's and the Code session's lists: the item after the last.
    fn remeasure_tails(&mut self, cx: &App) {
        let tail = self.open_chat.entries(cx).len();
        self.chat_list.list.remeasure_items(tail..tail + 1);
        if let super::View::Code(view) = &self.view {
            let tail = view.blocks.len();
            view.list.remeasure_items(tail..tail + 1);
        }
    }
}
