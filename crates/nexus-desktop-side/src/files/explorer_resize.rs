//! The right edge of the file tree in IDE mode.
use std::rc::Rc;

use gpui_kit::base::ResizeHandleState;
use gpui_kit::component::resizable::{HandleEdge, resize_handle};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Files;

pub(super) const MAX_EXPLORER_SHARE: f32 = 0.40;

#[derive(Clone)]
pub(super) struct ResizeExplorer;

impl Render for ResizeExplorer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl Files {
    pub(super) fn render_explorer_resize(cx: &mut Context<Self>) -> impl IntoElement {
        resize_handle("ide-explorer-resize", Axis::Horizontal)
            .inside(HandleEdge::Trailing)
            .with_appearance(Rc::new(|handle, _, _| {
                (handle.state() == ResizeHandleState::Idle).then(|| Empty.into_any_element())
            }))
            .debug_selector(|| "ide-explorer-resize".into())
            .tooltip(|window, cx| Tooltip::new("Drag to resize Files. Double-click to reset.").build(window, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        this.explorer_width = None;
                        cx.notify();
                    }
                }),
            )
            .on_drag(ResizeExplorer, |_, _, _, cx| cx.new(|_| ResizeExplorer))
    }

    pub(super) fn resize_explorer(
        &mut self,
        event: &DragMoveEvent<ResizeExplorer>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let maximum = f32::from(event.bounds.size.width) * MAX_EXPLORER_SHARE;
        let requested = f32::from(event.event.position.x - event.bounds.left()).round();
        let next = Some(requested.clamp(140_f32.min(maximum), maximum));
        if self.explorer_width != next {
            self.explorer_width = next;
            cx.notify();
        }
    }
}
