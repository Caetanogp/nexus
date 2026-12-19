//! Open a window now, with GPUI Kit's root around the view.
//!
//! `gpui_kit::open_window` returns a task since GPUI 0.3.0: the window opens on a later tick. The app's callers use
//! the handle at once (set a global, activate the window, read the view), so this keeps the old order. It does what
//! `gpui_kit::open_window` does, through GPUI's synchronous path (`App::open_window_sync`, a Nexus change in
//! `vendor/gpui`).

use gpui_kit::{AnyWindowHandle, App, AppContext, Entity, Render, Window, WindowOptions, base::Root};

/// Open a window with `build`'s view inside GPUI Kit's `Root`, and return the window and the view.
pub fn open_window<V: Render>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> anyhow::Result<(AnyWindowHandle, Entity<V>)> {
    let mut built = None;
    let window = cx.open_window_sync(options, |window, cx| {
        let view = build(window, cx);
        built = Some(view.clone());
        cx.new(|cx| Root::new(view, window, cx))
    })?;
    let view = built.ok_or_else(|| anyhow::anyhow!("the window was opened without its view"))?;
    Ok((window.into(), view))
}
