//! The Changes tab's diff as a view of its own, drawn from GPUI's view cache while nothing in it changed. A key typed
//! in the commit message then redraws the message box, not the diff (code guide, "Notify the smallest view"). On a
//! slow frame (a debug build, software rendering) the diff doubled what each key cost, and a burst of keys showed
//! seconds late.

use gpui_kit::component::diff::DiffState;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::changes::Changes;

pub struct DiffPane {
    changes: WeakEntity<Changes>,
    /// It draws again when the tab or the diff's own state says something changed.
    _observe: [Subscription; 2],
}

impl DiffPane {
    pub fn new(changes: &Entity<Changes>, diff: &Entity<DiffState>, cx: &mut Context<Self>) -> DiffPane {
        DiffPane {
            changes: changes.downgrade(),
            _observe: [
                cx.observe(changes, |_, _, cx| cx.notify()),
                cx.observe(diff, |_, _, cx| cx.notify()),
            ],
        }
    }

    /// The pane where the diff goes in the tab: the room the picker and the commit box leave.
    pub fn element(pane: &Entity<DiffPane>) -> AnyElement {
        let mut style = StyleRefinement::default();
        style.flex_grow = Some(1.);
        style.flex_shrink = Some(1.);
        style.flex_basis = Some(relative(0.).into());
        style.size.width = Some(relative(1.).into());
        style.min_size.height = Some(px(0.).into());
        pane.clone().cached(style).into_any_element()
    }
}

impl Render for DiffPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.changes
            .update(cx, |changes, cx| changes.render_diff_body(window, cx))
            .unwrap_or_else(|_| div().into_any_element())
    }
}
