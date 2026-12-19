//! Colours as themes write them, and how readable text on a surface is (WCAG 2.2).
//!
//! Two syntaxes: a catalog manifest takes hex only ([`parse`]); a theme kept on the account also takes the short hex
//! forms, `rgb()`/`rgba()` and `oklch()` ([`parse_css`]). Either way a colour is held as whole sRGB bytes and an alpha
//! of whole 1/255 steps, the form [`to_hex`] writes back, so every app measures the colour the server stores.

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

/// A reader over colour text, for the server's patterns:
/// `rgba?\(\s*N%?\s*(,\s*|\s+)N%?\s*(,\s*|\s+)N%?\s*((,|/)\s*N%?\s*)?\)` and
/// `oklch\(\s*N%?\s+N\s+N(deg)?\s*(/\s*N%?\s*)?\)`, where `N` is `[+-]?(\d+\.?\d*|\.\d+)`, letters in any case.
struct Scan<'a>(&'a str);

impl<'a> Scan<'a> {
    /// Skips white space; whether there was any.
    fn space(&mut self) -> bool {
        let before = self.0.len();
        self.0 = self.0.trim_start();
        self.0.len() < before
    }

    fn eat(&mut self, c: char) -> bool {
        self.0.strip_prefix(c).map(|rest| self.0 = rest).is_some()
    }

    /// `word` in any case (a pattern's `(?i)`, which also takes the Kelvin sign for `k`).
    fn word(&mut self, word: &str) -> bool {
        let mut chars = self.0.char_indices();
        for want in word.chars() {
            match chars.next() {
                Some((_, c)) if c.to_ascii_lowercase() == want || (want == 'k' && c == '\u{212A}') => {}
                _ => return false,
            }
        }
        self.0 = &self.0[chars.next().map_or(self.0.len(), |(at, _)| at)..];
        true
    }

    /// `N`, then whether a `%` follows it.
    fn number(&mut self) -> Option<(f64, bool)> {
        let bytes = self.0.as_bytes();
        let digits = |from: usize| bytes[from..].iter().take_while(|b| b.is_ascii_digit()).count();
        let mut at = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
        let whole = digits(at);
        at += whole;
        if bytes.get(at) == Some(&b'.') {
            let fraction = digits(at + 1);
            if whole == 0 && fraction == 0 {
                return None;
            }
            at += 1 + fraction;
        } else if whole == 0 {
            return None;
        }
        let (text, rest) = self.0.split_at(at);
        self.0 = rest;
        Some((number(text)?, self.eat('%')))
    }

    /// The closing `)`, and nothing after it.
    fn close(&mut self) -> bool {
        self.eat(')') && self.0.is_empty()
    }
}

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
fn alpha((n, percent): (f64, bool)) -> f64 {
    if percent { n / 100. } else { n }
}

/// `rgb()` or `rgba()`: three channels of 0 to 255 or percentages, separated by commas or spaces, and an optional
/// alpha after `,` or `/`.
fn rgb(value: &str) -> Option<Rgba> {
    let mut scan = Scan(value);
    if !scan.word("rgb") {
        return None;
    }
    scan.word("a");
    if !scan.eat('(') {
        return None;
    }
    scan.space();
    let mut channels = [0.; 3];
    for (at, channel) in channels.iter_mut().enumerate() {
        let (n, percent) = scan.number()?;
        *channel = if percent { n / 100. * 255. } else { n };
        if at < 2 {
            let spaced = scan.space();
            if scan.eat(',') {
                scan.space();
            } else if !spaced {
                return None;
            }
        }
    }
    scan.space();
    let mut a = 1.;
    if scan.eat(',') || scan.eat('/') {
        scan.space();
        a = alpha(scan.number()?);
        scan.space();
    }
    scan.close()
        .then(|| from_channels(channels[0], channels[1], channels[2], a))
}

/// `oklch()`: lightness 0 to 1 or a percentage, chroma up to 0.5, a hue (optionally in `deg`), an optional alpha.
fn oklch(value: &str) -> Option<Rgba> {
    let mut scan = Scan(value);
    if !scan.word("oklch") || !scan.eat('(') {
        return None;
    }
    scan.space();
    let (lightness, percent) = scan.number()?;
    let lightness = lightness / if percent { 100. } else { 1. };
    if !scan.space() {
        return None;
    }
    let (chroma, false) = scan.number()? else {
        return None;
    };
    if !scan.space() {
        return None;
    }
    let (hue, false) = scan.number()? else {
        return None;
    };
    scan.word("deg");
    scan.space();
    let mut a = 1.;
    if scan.eat('/') {
        scan.space();
        a = alpha(scan.number()?);
        scan.space();
    }
    if !scan.close() || !(0.0..=1.0).contains(&lightness) || !(0.0..=0.5).contains(&chroma) {
        return None;
    }
    let (r, g, b) = oklch_to_srgb(lightness, chroma, hue);
    Some(from_channels(r, g, b, a))
}

/// A colour as a theme kept on the account may write it: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`/`rgba()`
/// (numbers or percentages, commas or spaces, an optional alpha) or `oklch()` (lightness 0 to 1 or a percentage, chroma
/// up to 0.5, a hue, an optional alpha). Surrounding spaces are ignored; anything else is refused.
pub fn parse_css(text: &str) -> Option<Rgba> {
    if text.chars().count() > MAX_TEXT {
        return None;
    }
    let value = text.trim();
    if let Some(hex) = value.strip_prefix('#') {
        if !matches!(hex.len(), 3 | 4 | 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut digits = hex.to_string();
        if digits.len() <= 4 {
            digits = digits.chars().flat_map(|c| [c, c]).collect();
        }
        let pair = |at: usize| f64::from(u8::from_str_radix(&digits[at..at + 2], 16).unwrap_or(0));
        let a = if digits.len() == 8 { pair(6) / 255. } else { 1. };
        return Some(from_channels(pair(0), pair(2), pair(4), a));
    }
    rgb(value).or_else(|| oklch(value))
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
