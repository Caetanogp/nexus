//! Colours as themes write them, and how readable text on a surface is (WCAG 2.2).
//!
//! Two syntaxes: a catalog manifest takes hex only ([`parse`]); a theme kept on the account also takes the short hex
//! forms, `rgb()`/`rgba()` and `oklch()` ([`parse_css`]). Either way a colour is held as whole sRGB bytes and an alpha
//! of whole 1/255 steps, the form [`to_hex`] writes back, so every app measures the colour the server stores.

use std::sync::LazyLock;

use regex::Regex;

/// A colour, each channel from 0 to 1, in whole steps of 1/255.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    /// `0xrrggbb`, opaque.
    pub fn rgb(hex: u32) -> Rgba {
        let [_, r, g, b] = hex.to_be_bytes();
        Rgba::from_bytes(r, g, b, 255)
    }

    /// `0xrrggbbaa`.
    pub fn from_rgba(hex: u32) -> Rgba {
        let [r, g, b, a] = hex.to_be_bytes();
        Rgba::from_bytes(r, g, b, a)
    }

    fn from_bytes(r: u8, g: u8, b: u8, a: u8) -> Rgba {
        let unit = |byte: u8| f64::from(byte) / 255.;
        Rgba {
            r: unit(r),
            g: unit(g),
            b: unit(b),
            a: unit(a),
        }
    }

    pub fn is_opaque(self) -> bool {
        self.a >= 1.
    }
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

const NUM: &str = r"[+-]?(?:\d+\.?\d*|\.\d+)";

static HEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$").expect("a valid pattern"));
static RGB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)^rgba?\(\s*({NUM})(%?)\s*(?:,\s*|\s+)({NUM})(%?)\s*(?:,\s*|\s+)({NUM})(%?)\s*(?:(?:,|/)\s*({NUM})(%?)\s*)?\)$"
    ))
    .expect("a valid pattern")
});
static OKLCH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)^oklch\(\s*({NUM})(%?)\s+({NUM})\s+({NUM})(?:deg)?\s*(?:/\s*({NUM})(%?)\s*)?\)$"
    ))
    .expect("a valid pattern")
});

/// The longest colour text read; longer is refused before any pattern runs.
const MAX_TEXT: usize = 80;

fn number(text: &str) -> Option<f64> {
    text.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// A channel of 0 to 255, clamped and rounded to a whole byte.
fn byte(n: f64) -> f64 {
    n.clamp(0., 255.).round()
}

/// sRGB bytes and an alpha from 0 to 1, as the account form holds them before [`to_hex`] rounds the alpha.
fn from_channels(r: f64, g: f64, b: f64, a: f64) -> Rgba {
    Rgba {
        r: byte(r) / 255.,
        g: byte(g) / 255.,
        b: byte(b) / 255.,
        // The alpha is kept as the hex form writes it: a whole step of 1/255.
        a: byte(a.clamp(0., 1.) * 255.) / 255.,
    }
}

/// An alpha written as a number from 0 to 1, or a percentage.
fn alpha(text: Option<&str>, percent: &str) -> Option<f64> {
    match text {
        None => Some(1.),
        Some(text) => number(text).map(|n| if percent.is_empty() { n } else { n / 100. }),
    }
}

/// A colour as a theme kept on the account may write it: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`/`rgba()`
/// (numbers or percentages, commas or spaces, an optional alpha) or `oklch()` (lightness 0 to 1 or a percentage, chroma
/// up to 0.5, a hue, an optional alpha). Surrounding spaces are ignored; anything else is refused.
pub fn parse_css(text: &str) -> Option<Rgba> {
    if text.chars().count() > MAX_TEXT {
        return None;
    }
    let value = text.trim();
    if let Some(hex) = HEX.captures(value) {
        let mut digits = hex[1].to_string();
        if digits.len() <= 4 {
            digits = digits.chars().flat_map(|c| [c, c]).collect();
        }
        let pair = |at: usize| f64::from(u8::from_str_radix(&digits[at..at + 2], 16).unwrap_or(0));
        let a = if digits.len() == 8 { pair(6) / 255. } else { 1. };
        return Some(from_channels(pair(0), pair(2), pair(4), a));
    }
    if let Some(c) = RGB.captures(value) {
        let channel = |at: usize, percent: usize| -> Option<f64> {
            let n = number(&c[at])?;
            Some(if c[percent].is_empty() { n } else { n / 100. * 255. })
        };
        let percent = c.get(8).map_or("", |m| m.as_str());
        let a = alpha(c.get(7).map(|m| m.as_str()), percent)?;
        return Some(from_channels(channel(1, 2)?, channel(3, 4)?, channel(5, 6)?, a));
    }
    if let Some(c) = OKLCH.captures(value) {
        let lightness = number(&c[1])? / if c[2].is_empty() { 1. } else { 100. };
        let chroma = number(&c[3])?;
        let hue = number(&c[4])?;
        let percent = c.get(6).map_or("", |m| m.as_str());
        let a = alpha(c.get(5).map(|m| m.as_str()), percent)?;
        if !(0.0..=1.0).contains(&lightness) || !(0.0..=0.5).contains(&chroma) {
            return None;
        }
        let (r, g, b) = oklch_to_srgb(lightness, chroma, hue);
        return Some(from_channels(r, g, b, a));
    }
    None
}

/// OKLCH to sRGB bytes (0 to 255, rounded), out-of-gamut channels clamped.
fn oklch_to_srgb(lightness: f64, chroma: f64, hue: f64) -> (f64, f64, f64) {
    let angle = hue.to_radians();
    let (a, b) = (chroma * angle.cos(), chroma * angle.sin());
    let l = (lightness + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (lightness - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (lightness - 0.0894841775 * a - 1.291485548 * b).powi(3);
    let linear = [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
    ];
    let encode = |v: f64| {
        let x = v.clamp(0., 1.);
        byte(
            255. * if x <= 0.0031308 {
                12.92 * x
            } else {
                1.055 * x.powf(1. / 2.4) - 0.055
            },
        )
    };
    (encode(linear[0]), encode(linear[1]), encode(linear[2]))
}

/// Lower-case hex, with an alpha pair only when the colour is see-through: the one form a theme is stored in.
pub fn to_hex(colour: Rgba) -> String {
    let pair = |n: f64| format!("{:02x}", byte(n * 255.) as u8);
    let alpha = if colour.a < 1. { pair(colour.a) } else { String::new() };
    format!("#{}{}{}{alpha}", pair(colour.r), pair(colour.g), pair(colour.b))
}

/// `top` with its alpha laid over `base`, opaque.
pub fn over(top: Rgba, base: Rgba) -> Rgba {
    let mix = |a: f64, b: f64| a * top.a + b * (1. - top.a);
    Rgba {
        r: mix(top.r, base.r),
        g: mix(top.g, base.g),
        b: mix(top.b, base.b),
        a: 1.,
    }
}

/// WCAG relative luminance of an opaque colour.
pub fn luminance(colour: Rgba) -> f64 {
    let linear = |c: f64| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(colour.r) + 0.7152 * linear(colour.g) + 0.0722 * linear(colour.b)
}

/// WCAG contrast between two opaque colours, from 1 to 21.
pub fn contrast(a: Rgba, b: Rgba) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Contrast of `text` on `surface` as a page shows them: the surface laid over white, the text over that surface.
pub fn contrast_over_white(text: Rgba, surface: Rgba) -> f64 {
    let white = Rgba::rgb(0xffffff);
    let ground = over(surface, white);
    contrast(over(text, ground), ground)
}

/// The least contrast text needs (WCAG 2.2 AA, normal text).
pub const MIN_CONTRAST: f64 = 4.5;
