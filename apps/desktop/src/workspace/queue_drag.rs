//! Dropping a dragged queued message on another row of the open Code session. The drag itself (the grip, the preview
//! and where a drop lands) is `nexus_desktop_ui::queue_drag`.

use gpui_kit::Context;

use super::{View, Workspace};
pub(super) use crate::ui::queue_drag::{QueuedDrag, drop_before, grip};

impl Workspace {
    /// `drag` was dropped on the queued row `target` of the open session: the engine moves it there.
    pub(super) fn drop_queued(&mut self, drag: &QueuedDrag, target: i64, cx: &mut Context<Self>) {
        let View::Code(view) = &self.view else {
            return;
        };
        if view.id != drag.thread() || view.dock.acting.contains(&drag.seq()) {
            return;
        }
        let order: Vec<i64> = view
            .blocks
            .iter()
            .filter_map(|block| match block {
                crate::code::Block::Queued { seq, .. } => Some(*seq),
                _ => None,
            })
            .collect();
        let Some(before) = drop_before(&order, drag.seq(), target) else {
            return;
        };
        if let Some(runs) = self.runs(drag.thread()) {
            runs.queue_move(drag.thread().to_string(), drag.seq(), before);
        }
        cx.notify();
    }
}
