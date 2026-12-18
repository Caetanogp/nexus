//! GPUI's element inspector: pick an element in a window, then read its bounds, its style and the line of code that
//! built it. GPUI Kit draws the panel (`gpui_kit::component::inspector`), at the window's right edge.
//!
//! Debug builds have it, and release and dist builds have none of it. For a fast build with it, turn debug assertions
//! on: `CARGO_PROFILE_FAST_DEBUG_ASSERTIONS=true cargo run --profile fast`. There is no cargo feature for it:
//! gpui-kit's `inspector` feature names the optional gpui-fast, which Cargo then puts in the lockfile, and gpui-fast's
//! pinned taffy conflicts with our vendored gpui-pre.
//!
//! Open it in one of three ways:
//!
//! - Ctrl+Shift+I (Cmd+Alt+I on macOS): GPUI Kit's `inspector::ToggleInspector`, the front window.
//! - `NEXUS_INSPECTOR=1` at launch: every main window opens with it ([`open_at_start`]).
//! - The debug driver's `{"cmd":"inspector"}` (`nexus-desktop-services/src/debug_driver.rs`): the front window, also
//!   on a virtual display where no window is active and the key's action finds none.

use gpui_kit::{AnyWindowHandle, App, Window};

/// The variable that opens the inspector on each main window at launch: `NEXUS_INSPECTOR=1`.
pub const ENV: &str = "NEXUS_INSPECTOR";

/// Whether this build has the inspector.
pub const AVAILABLE: bool = cfg!(debug_assertions);

/// Open or close the inspector on `window`. Answers false, and does nothing, in a build without it.
pub fn toggle(window: &mut Window, cx: &mut App) -> bool {
    #[cfg(debug_assertions)]
    window.toggle_inspector(cx);
    #[cfg(not(debug_assertions))]
    let _ = (window, cx);
    AVAILABLE
}

/// Open the inspector on a window that just opened, when `NEXUS_INSPECTOR=1`.
pub fn open_at_start(window: AnyWindowHandle, cx: &mut App) {
    if AVAILABLE
        && std::env::var(ENV).is_ok_and(|value| value == "1")
        && let Err(error) = window.update(cx, |_, window, cx| toggle(window, cx))
    {
        log::warn!("{ENV}: the window closed before the inspector opened: {error:#}");
    }
}
