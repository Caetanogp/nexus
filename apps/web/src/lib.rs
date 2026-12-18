//! Nexus in the browser: GPUI on its web platform, built to WebAssembly (README.md).
//!
//! The page (`web/index.html`, or nexus.inc's `/app/gpui`) loads `nexus_web.js`, which runs [`start`]. GPUI draws into
//! the page's one canvas with WebGPU, else WebGL2.

pub mod app;
pub mod gateway;
mod preview;
pub mod sse;
pub mod theme;

/// The fonts the app draws with. The browser exposes no system fonts to GPUI.
pub const FONTS: [&[u8]; 4] = [
    include_bytes!("../../desktop/assets/fonts/DMSans-Regular.ttf"),
    include_bytes!("../../desktop/assets/fonts/DMSans-Medium.ttf"),
    include_bytes!("../../desktop/assets/fonts/DMSans-SemiBold.ttf"),
    include_bytes!("../../desktop/assets/fonts/GeistMono-Regular.ttf"),
];

/// Sets up the app's globals and opens its window.
pub fn run(cx: &mut gpui_kit::App) {
    gpui_kit::init(cx);
    let fonts = FONTS.iter().map(|font| std::borrow::Cow::Borrowed(*font)).collect();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        log::error!("fonts: {error}");
    }
    app::open(cx);
}

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    gpui_kit::platform::web_init();
    // web_init logs at debug, which floods the console with renderer detail.
    log::set_max_level(log::LevelFilter::Info);
    gpui_kit::platform::single_threaded_web().run(run);
}
