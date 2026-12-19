//! Colours as themes write them, `#rrggbb` or `#rrggbbaa`, and how readable text on a surface is (WCAG 2.2).

/// A colour, each channel from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    /// `0xrrggbb`, opaque.
    pub fn rgb(hex: u32) -> Rgba {
        let [_, r, g, b] = hex.to_be_bytes().map(channel);
        Rgba { r, g, b, a: 1. }
    }

    /// `0xrrggbbaa`.
    pub fn from_rgba(hex: u32) -> Rgba {
        let [r, g, b, a] = hex.to_be_bytes().map(channel);
        Rgba { r, g, b, a }
    }

    pub fn is_opaque(self) -> bool {
        self.a >= 1.
    }
}

fn channel(byte: u8) -> f32 {
    f32::from(byte) / 255.
}

/// `#rrggbb` or `#rrggbbaa`, in any case. Nothing else: no names, no `rgb()`, no shorthand.
pub fn parse(text: &str) -> Option<Rgba> {
    let hex = text.strip_prefix('#')?;
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(Rgba::rgb(value)),
        8 => Some(Rgba::from_rgba(value)),
        _ => None,
    }
}

/// `top` with its alpha laid over `base`, opaque.
pub fn over(top: Rgba, base: Rgba) -> Rgba {
    let mix = |a: f32, b: f32| a * top.a + b * (1. - top.a);
    Rgba {
        r: mix(top.r, base.r),
        g: mix(top.g, base.g),
        b: mix(top.b, base.b),
        a: 1.,
    }
}

/// WCAG relative luminance of an opaque colour.
pub fn luminance(colour: Rgba) -> f32 {
    let linear = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(colour.r) + 0.7152 * linear(colour.g) + 0.0722 * linear(colour.b)
}

/// WCAG contrast between two opaque colours, from 1 to 21.
pub fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The least contrast text needs (WCAG 2.2 AA, normal text).
pub const MIN_CONTRAST: f32 = 4.5;
