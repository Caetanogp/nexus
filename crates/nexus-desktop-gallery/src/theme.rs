//! The app's look outside the app: its fonts, the UI crate's palette global and GPUI Kit's theme, as the desktop app
//! sets them (`apps/desktop/src/main.rs`, `workspace::apply_kit_theme`).

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use nexus_desktop_ui::palette::{self, Palette};
use nexus_desktop_ui::tokens;

/// The app's fonts: DM Sans for the interface on Linux, Geist Mono for code.
const FONTS: [&[u8]; 6] = [
    include_bytes!("../../../apps/desktop/assets/fonts/DMSans-Regular.ttf"),
    include_bytes!("../../../apps/desktop/assets/fonts/DMSans-Medium.ttf"),
    include_bytes!("../../../apps/desktop/assets/fonts/DMSans-SemiBold.ttf"),
    include_bytes!("../../../apps/desktop/assets/fonts/DMSans-Bold.ttf"),
    include_bytes!("../../../apps/desktop/assets/fonts/GeistMono-Regular.ttf"),
    include_bytes!("../../../apps/desktop/assets/fonts/GeistMono-Medium.ttf"),
];

/// Once at start, after `gpui_kit::init`: fonts, tooltip timing, grayscale text and the light theme.
pub fn init(dark: bool, cx: &mut App) {
    let fonts = FONTS.into_iter().map(std::borrow::Cow::Borrowed).collect();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("gallery: fonts: {error}");
    }
    cx.set_text_rendering_mode(TextRenderingMode::Grayscale);
    nexus_desktop_ui::tooltip::install(cx);
    apply(dark, None, cx);
}

/// Light or dark for every widget: the UI crate's `palette::Theme` and GPUI Kit's theme (inputs, Markdown, tooltips).
pub fn apply(dark: bool, window: Option<&mut Window>, cx: &mut App) {
    let palette = Palette::nexus(dark);
    cx.set_global(palette::Theme(palette));
    Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, window, cx);
    Theme::update(cx, |theme| {
        theme.font_family = tokens::UI_FONT.into();
        theme.mono_font_family = tokens::CODE_FONT.into();
        theme.popover = palette.menu;
        theme.popover_foreground = palette.foreground;
        theme.border = palette.border;
    });
}
