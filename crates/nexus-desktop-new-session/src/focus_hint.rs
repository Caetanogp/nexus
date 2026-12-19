//! A chip the keyboard reaches, with its hint under it while it has the focus: a tooltip shows on hover only, and a chip
//! that dropped its name to fit says nothing else.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::palette::Palette;

#[derive(gpui_kit::IntoElement)]
pub struct FocusHint {
    pub id: &'static str,
    pub chip: Stateful<Div>,
    pub hint: SharedString,
    /// Its menu is open: the menu says it all, over the hint's place.
    pub open: bool,
    pub palette: Palette,
}

/// The chip's focus, drawn again as it comes and goes.
struct ChipFocus {
    handle: FocusHandle,
    _listeners: [Subscription; 2],
}

impl RenderOnce for FocusHint {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let FocusHint {
            id,
            chip,
            hint,
            open,
            palette,
        } = self;
        let state = window.use_keyed_state(SharedString::from(format!("{id}-focus")), cx, |window, cx| {
            let handle = cx.focus_handle().tab_stop(true);
            let on_focus = cx.on_focus(&handle, window, |_, _, cx| cx.notify());
            let on_blur = cx.on_blur(&handle, window, |_, _, cx| cx.notify());
            ChipFocus {
                handle,
                _listeners: [on_focus, on_blur],
            }
        });
        let handle = state.read(cx).handle.clone();
        let shown = handle.is_focused(window) && !open;
        div()
            .relative()
            .min_w_0()
            .child(
                chip.track_focus(&handle)
                    .tab_index(0)
                    .focus_visible(|style| style.bg(palette.hover))
                    // A press opens the menu and leaves the focus where the person types.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default()),
            )
            .when(shown, |frame| {
                let hint = Tooltip::new(hint).build(window, cx);
                frame.child(
                    deferred(
                        div()
                            .debug_selector(move || format!("{id}-hint"))
                            .absolute()
                            .top_full()
                            .left_0()
                            .child(hint),
                    )
                    .with_priority(1),
                )
            })
    }
}
