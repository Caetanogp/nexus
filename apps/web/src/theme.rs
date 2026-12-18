//! The desktop app's colours and sizes (`crates/nexus-desktop-ui/src/palette.rs` and `tokens.rs`), light and dark.
//!
//! A copy for now: `nexus-desktop-ui` depends on crates that do not build for wasm (README.md, "What is left"). When
//! it does, this file goes and the app reads `nexus_desktop_ui::palette`.

use gpui_kit::{Hsla, WindowAppearance, rgb, rgba};

/// The interface face. The browser has no system font GPUI can read, so the app registers DM Sans (`lib.rs`), as the
/// desktop app does on Linux.
pub const UI_FONT: &str = "DM Sans";
pub const SIDEBAR: f32 = 256.;
pub const HEAD: f32 = 44.;
pub const ROW_HEIGHT: f32 = 32.;
pub const ROW_RADIUS: f32 = 8.;
pub const COMPOSER_RADIUS: f32 = 16.;
/// The transcript's column, as the desktop's standard chat width.
pub const CHAT_WIDTH: f32 = 720.;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub background: Hsla,
    pub sidebar: Hsla,
    pub raised: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub foreground: Hsla,
    pub muted: Hsla,
    pub border: Hsla,
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    pub bubble: Hsla,
    pub destructive: Hsla,
}

impl Palette {
    pub fn for_appearance(appearance: WindowAppearance) -> Palette {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Palette::dark(),
            WindowAppearance::Light | WindowAppearance::VibrantLight => Palette::light(),
        }
    }

    fn light() -> Palette {
        Palette {
            background: rgb(0xFBFBFC).into(),
            sidebar: rgb(0xF2F2F4).into(),
            raised: rgb(0xFFFFFF).into(),
            hover: rgba(0x00000009).into(),
            selected: rgba(0x0000000D).into(),
            foreground: rgb(0x1C1C1E).into(),
            muted: rgb(0x5C5C60).into(),
            border: rgb(0xDCDCDF).into(),
            primary: rgb(0x111113).into(),
            primary_foreground: rgb(0xFFFFFF).into(),
            bubble: rgba(0x0000000D).into(),
            destructive: rgb(0x961C27).into(),
        }
    }

    fn dark() -> Palette {
        Palette {
            background: rgb(0x18181A).into(),
            sidebar: rgb(0x1C1C1E).into(),
            raised: rgb(0x323236).into(),
            hover: rgba(0xFFFFFF0D).into(),
            selected: rgba(0xFFFFFF14).into(),
            foreground: rgb(0xF2F2F4).into(),
            muted: rgb(0xA1A1A6).into(),
            border: rgb(0x2E2E30).into(),
            primary: rgb(0xF2F2F4).into(),
            primary_foreground: rgb(0x111113).into(),
            bubble: rgba(0xFFFFFF14).into(),
            destructive: rgb(0xFF8A84).into(),
        }
    }
}
