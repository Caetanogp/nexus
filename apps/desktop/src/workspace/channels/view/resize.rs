//! Board's right divider shares the native Workbench sizing and keyboard rules.
//! The header and both editors use the same split. Narrow windows never overwrite a preference.
use super::*;
use nexus_desktop_core::pane_resize;
use std::time::Duration;

pub(in crate::workspace::channels) struct Split {
    pub(super) width: Option<f32>,
    focus: FocusHandle,
    save: Option<Task<()>>,
}

impl Split {
    pub(in crate::workspace::channels) fn new(cx: &mut Context<Channels>) -> Self {
        Self {
            width: crate::paths::board_pane_width(),
            focus: cx.focus_handle(),
            save: None,
        }
    }
}

impl Layout {
    fn maximum(self) -> f32 {
        // Leave the channel name, search and Nexus on their side of the
        // divider even when the collapsed sidebar adds its buttons here.
        const CHANNEL_HEADER_MIN: f32 = 154.;
        let room = self.pane + self.thread;
        let header_limit = (room - self.controls - CHANNEL_HEADER_MIN).floor();
        pane_resize::maximum(room, room).min(header_limit.max(pane_resize::MIN))
    }

    pub(super) fn with_preference(self, width: Option<f32>) -> Self {
        let Some(width) = width.filter(|w| self.thread > 0. && w.is_finite()) else {
            return self;
        };
        let thread = pane_resize::clamp(width, self.maximum());
        Self {
            pane: self.pane + self.thread - thread,
            thread,
            ..self
        }
    }
}

#[derive(Clone)]
struct Resize;

impl Render for Resize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl Channels {
    fn set_split_width(&mut self, width: Option<f32>, cx: &mut Context<Self>) {
        if self.split.width == width {
            return;
        }
        self.split.width = width;
        self.split.save = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            crate::paths::save_board_pane_width(width);
        }));
        cx.notify();
    }

    pub(super) fn resize_edge(&self, layout: Layout, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let maximum = layout.maximum();
        let name = if self.nexus.open {
            "Resize Nexus"
        } else {
            "Resize thread"
        };
        div()
            .id("board-resize")
            .debug_selector(|| "board-resize".into())
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(layout.thread - 4.))
            .w(px(8.))
            .cursor_col_resize()
            .track_focus(&self.split.focus)
            .tab_index(0)
            .aria_label(name)
            .hover(move |s| s.bg(p.strong.opacity(0.08)))
            .focus_visible(move |s| s.bg(p.strong.opacity(0.12)))
            .tooltip(|w, cx| Tooltip::new("Drag to resize · Double-click to reset").build(w, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, w, cx| {
                    w.focus(&this.split.focus, cx);
                    if event.click_count == 2 {
                        this.set_split_width(None, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if let Some(width) = pane_resize::key_width(layout.thread, maximum, &event.keystroke.key) {
                    this.set_split_width(Some(width), cx);
                    cx.stop_propagation();
                }
            }))
            .on_drag(Resize, |_, _, _, cx| cx.new(|_| Resize))
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<Resize>, w, cx| {
                let width = f32::from(w.viewport_size().width - event.event.position.x);
                this.set_split_width(Some(pane_resize::clamp(width, maximum)), cx);
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{Channels, Duration, Layout};

    #[test]
    fn drag_keeps_both_composers_usable_and_preserves_the_choice_after_shrinking() {
        for width in 280..=2100 {
            let layout = Layout::at(width as f32, 800., true);
            for preference in [None, Some(-1.), Some(568.), Some(8800.), Some(f32::NAN)] {
                let split = layout.with_preference(preference);
                assert!((split.pane + split.thread - width as f32).abs() < 0.01);
                if width < 810 {
                    assert_eq!(split.thread, 0.);
                } else {
                    assert!(split.pane >= 360. && split.thread >= 360.);
                }
            }
        }
        let wide = Layout::at(1184., 900., true);
        assert_eq!(wide.with_preference(Some(568.)).thread, 568.);
        assert_eq!(Layout::at(910., 900., true).with_preference(Some(568.)).thread, 546.);
        assert_eq!(wide.with_preference(None).thread, 440.);
    }

    #[test]
    fn a_wide_saved_thread_leaves_room_for_the_collapsed_sidebar_controls() {
        // Simulate the macOS title bar on every CI platform. At 980px the
        // normal 60% limit used to leave only 100px for the channel heading.
        for width in 810..=2100 {
            let mut layout = Layout::at(width as f32, 680., true);
            layout.controls = 292.;
            for preference in [None, Some(624.), Some(4096.)] {
                let body = layout.with_preference(preference);
                let header = body.for_header();
                assert!(header.pane >= 154.);
                assert_eq!(header.thread, body.thread);
                assert_eq!(header.pane + layout.controls, body.pane);
                assert_eq!(body.pane + body.thread, width as f32);
                assert!(body.thread <= layout.maximum());
            }
        }
        let wide = Layout::at(1640., 970., true).with_title_controls(true);
        assert_eq!(wide.with_preference(Some(624.)).thread, 624.);
    }

    #[gpui_kit::test]
    fn double_click_restores_auto_width_without_touching_the_workbench(cx: &mut gpui_kit::TestAppContext) {
        let _settings = crate::paths::IsolatedAppSettings::new();
        crate::paths::save_side_pane_width(532.);
        crate::paths::save_board_pane_width(Some(604.));
        super::super::super::init_test_window(cx);
        let (board, cx) = cx.add_window_view(|w, cx| Channels::new(None, w, cx));
        board.update(cx, |board, cx| {
            assert_eq!(board.split.width, Some(604.));
            board.set_split_width(None, cx);
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
        assert_eq!(crate::paths::board_pane_width(), None);
        assert_eq!(crate::paths::side_pane_width(), Some(532.));
    }
}
