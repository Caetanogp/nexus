//! A Code session's transcript fades out above its dock, in every Transparency mode, on the same ground as the rest
//! of the pane.
//!
//! On an opaque window the fade is the page's own color laid over the text, from clear to solid.
//!
//! A see-through window's pane lets the desktop through its wash and veil (`frost.rs`), so any fill laid over the text
//! is denser than the ground around it, and shows as a band. There, the wash and the veil leave out the strip at the
//! transcript's foot ([`mark`], [`paint_ground`]), and the strip paints the ground itself in two layers of the same
//! color: one under the text and one over it ([`layer`]). Together they let exactly as much of the desktop through as
//! the wash and veil do, so the ground matches the pane's, row by row. The layer over the text can take at most the
//! pane's whole cover (`Look::pane_cover`, 0.9 to 0.96), so the text fades to a few percent rather than to nothing. It
//! gets there a few pixels above the dock, so where the dock clips the text, the text is already that faint.
//!
//! The window stores 8 bits a channel, and the GPU rounds each layer to them as it blends. Two layers with the ideal
//! alphas round differently from the wash and veil they stand for, so the strip's ground would be a byte off on some
//! rows and show faint lines. Each row's quads are therefore picked so they store the bytes the wash and veil store
//! around the strip ([`rows`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{Bounds, ContentMask, Hsla, IntoElement, Pixels, Styled, Window, canvas, fill, point, px, size};

use crate::frost::Look;

/// The fade's height, from clear to the dock's edge: about two lines of text, so a line eases out rather than going in
/// one step.
pub(super) const HEIGHT: f32 = 48.;

/// The share of the strip, from its top, over which the fade rises; below it the text stays at its faintest.
const RISE: f32 = 0.85;

/// How the transcript's foot meets the dock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Foot {
    /// Opaque: the ground's color over the text, from clear to solid.
    Fade(Hsla),
    /// See-through, over the window's wash and veil: they are cut out of the strip, and their color at the pane's whole
    /// cover (`ground`'s alpha) is painted under and over the text. `wash` and `veil`: their alphas, whose bytes the
    /// strip matches.
    Split { ground: Hsla, wash: f32, veil: f32 },
    /// See-through with no veil of the window's to cut (the IDE layout): any fill would show as a band, so the text
    /// meets the dock's edge plainly.
    Plain,
}

/// How the foot fades in `look`. `ide`: the IDE layout, where the window paints no veil over the pane
/// (`Workspace::render`).
pub(super) fn foot(look: &Look, ide: bool) -> Foot {
    if look.veil.a >= 1. {
        Foot::Fade(look.veil)
    } else if !ide && look.wash != look.veil {
        // The wash and the veil are one color (`Look::at`), so the two of them are that color at the pane's cover.
        Foot::Split {
            ground: Hsla {
                a: look.pane_cover(),
                ..look.veil
            },
            wash: look.wash.a,
            veil: look.veil.a,
        }
    } else {
        Foot::Plain
    }
}

/// How far the fade has risen at `along`: from 0 at the strip's top, easing in and out, to 1 at [`RISE`] and below.
fn rise(along: f32) -> f32 {
    let x = (along / RISE).clamp(0., 1.);
    x * x * (3. - 2. * x)
}

/// The alphas of the layers under and over the text at `along` (0 at the strip's top, 1 at the dock's edge). Split, for
/// a ground of `cover` alpha: the two let through what the ground alone does, `(1 - under) * (1 - over) = 1 - cover`,
/// from the ground all under the text at the top to all over it where the fade has risen.
pub(super) fn alphas(foot: Foot, along: f32) -> (f32, f32) {
    let rise = rise(along.clamp(0., 1.));
    match foot {
        Foot::Fade(_) => (0., rise),
        Foot::Split { ground, .. } => {
            let over = ground.a * rise;
            let under = 1. - (1. - ground.a) / (1. - over);
            (under.clamp(0., 1.), over)
        }
        Foot::Plain => (0., 0.),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Layer {
    /// Before the transcript's list: under its text.
    Under,
    /// After the list: over its text.
    Over,
}

/// One of the strip's layers, at the foot of the `relative` transcript box. It paints in rows of device pixels, so
/// each row takes its exact alpha and no row's edge is antialiased into a seam.
pub(super) fn layer(foot: Foot, which: Layer) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let color = match foot {
                Foot::Fade(color) | Foot::Split { ground: color, .. } => color,
                Foot::Plain => return,
            };
            let bands = snapped(bounds, window.scale_factor());
            for (band, (under, over)) in bands.iter().zip(rows(foot, bands.len()).iter()) {
                let quads = match which {
                    Layer::Under => under,
                    Layer::Over => over,
                };
                for alpha in quads.iter().filter(|alpha| **alpha > 0.) {
                    window.paint_quad(fill(*band, Hsla { a: *alpha, ..color }));
                }
            }
        },
    )
    .absolute()
    .left_0()
    .right_0()
    .bottom_0()
    .h(px(HEIGHT))
}

thread_local! {
    /// The rows of each foot and height drawn lately: picking them takes a search ([`exact`]).
    static ROWS: RefCell<HashMap<[u32; 6], Rc<[Row]>>> = RefCell::new(HashMap::new());
}

/// A row of the strip: the alphas of the quads under the text, then over it, each painted in turn (0 paints none).
pub(super) type Row = ([f32; 2], [f32; 2]);

/// The quads under and over the text of each of `count` rows, top to bottom. Opaque, the ideal fade ([`alphas`]).
/// Split, each row's quads store what the wash and veil store around the strip ([`exact`]).
pub(super) fn rows(foot: Foot, count: usize) -> Rc<[Row]> {
    let ideal = move |row: usize| alphas(foot, (row as f32 + 0.5) / count as f32);
    let Foot::Split { ground, wash, veil } = foot else {
        return (0..count).map(|row| ([0.; 2], [ideal(row).1, 0.])).collect();
    };
    let key = [
        ground.h.to_bits(),
        ground.s.to_bits(),
        ground.l.to_bits(),
        wash.to_bits(),
        veil.to_bits(),
        count as u32,
    ];
    if let Some(rows) = ROWS.with(|cache| cache.borrow().get(&key).cloned()) {
        return rows;
    }
    let rgb = shader_rgb(ground);
    let target = land(land(CLEAR, rgb, wash).0, rgb, veil).0;
    let rows: Rc<[Row]> = (0..count)
        .map(|row| exact(rgb, target, (wash, veil), ideal(row).1))
        .collect();
    ROWS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > 32 {
            cache.clear();
        }
        cache.insert(key, rows.clone());
    });
    rows
}

/// A window's pixel where nothing is painted.
pub(super) const CLEAR: [u8; 4] = [0; 4];

/// The row that stores `target` on a clear pixel and hides the text about as much as an `over` alpha would.
///
/// The pane's own two quads, `wash` then `veil`, store it whatever the GPU's rounding: so does a row that paints them
/// both under the text (hiding none of it), the wash under and the veil over (hiding `veil`), or both over (hiding the
/// pane's whole cover). A row near one of those takes it. Between them, one quad under and one over, with the over
/// one's alpha near `over`: whole bytes where they store it, else nudged within their bytes. Ties go to a pair clear
/// of any rounding edge, so a GPU that rounds a hair differently still lands on it. Where no pair stores the color,
/// the nearest of the pane's own rows.
fn exact(rgb: [f32; 3], target: [u8; 4], (wash, veil): (f32, f32), over: f32) -> Row {
    let cover = 1. - (1. - wash) * (1. - veil);
    let own: [(f32, Row); 3] = [
        (0., ([wash, veil], [0.; 2])),
        (veil, ([wash, 0.], [veil, 0.])),
        (cover, ([0.; 2], [wash, veil])),
    ];
    let nearest = |within: f32| {
        own.iter()
            .filter(|(hides, _)| (hides - over).abs() <= within)
            .min_by(|a, b| (a.0 - over).abs().total_cmp(&(b.0 - over).abs()))
            .map(|(_, row)| *row)
    };
    if let Some(row) = nearest(4. / 255.) {
        return row;
    }
    let top = (cover * 255.).round() as i32;
    let wanted = (over * 255.).round() as i32;
    let overs = || (wanted - 4).max(0)..=(wanted + 4).min(top);
    // The best pair yet: its score (bytes off, near a rounding edge, distance from `over`) and its alphas.
    type Best = Option<((u32, bool, i32), (f32, f32))>;
    let mut best: Best = None;
    let try_pair = |best: &mut Best, under: f32, over: f32| {
        let (bytes, room) = layers(rgb, ([under / 255., 0.], [over / 255., 0.]));
        // A color byte off shows; the alpha a byte off moves what the desktop adds by 1/255, which does not.
        let off: u32 = bytes
            .iter()
            .zip(target)
            .enumerate()
            .map(|(channel, (a, b))| a.abs_diff(b) as u32 * if channel < 3 { 4 } else { 1 })
            .sum();
        let score = (off, room < 0.05, (over.round() as i32 - wanted).abs());
        if best.is_none_or(|(kept, _)| score < kept) {
            *best = Some((score, (under / 255., over / 255.)));
        }
    };
    for over in overs() {
        for under in 0..=255 {
            try_pair(&mut best, under as f32, over as f32);
        }
    }
    // No whole-byte pair stores it: an alpha a little off its byte stores the same alpha byte, but rounds the color's
    // bytes differently. Nudge both within their bytes.
    if best.is_some_and(|((off, ..), _)| off > 0) {
        for over in overs() {
            for under in 0..=255 {
                for nudge_over in -3..=3 {
                    for nudge_under in -3..=3 {
                        try_pair(
                            &mut best,
                            under as f32 + nudge_under as f32 / 8.,
                            (over as f32 + nudge_over as f32 / 8.).max(0.),
                        );
                    }
                }
            }
        }
    }
    match best {
        Some(((off, ..), (under, over))) if off < 4 => ([under, 0.], [over, 0.]),
        _ => nearest(1.).unwrap_or(own[0].1),
    }
}

/// The bytes a row's quads store on a clear pixel, and how near any rounding came to its edge.
pub(super) fn layers(rgb: [f32; 3], (under, over): Row) -> ([u8; 4], f32) {
    let mut pixel = CLEAR;
    let mut room = f32::MAX;
    for alpha in under.into_iter().chain(over) {
        if alpha > 0. {
            let (next, near) = land(pixel, rgb, alpha);
            pixel = next;
            room = room.min(near);
        }
    }
    (pixel, room)
}

/// `rgb` at `alpha` blended onto `pixel` as the GPU does it: the premultiplied source is rounded to bytes, then laid
/// over what keeps showing, and the sum rounded again. Also how near any rounding came to its edge (0.5 is the
/// farthest).
pub(super) fn land(pixel: [u8; 4], rgb: [f32; 3], alpha: f32) -> ([u8; 4], f32) {
    let mut room = f32::MAX;
    let mut to_byte = |value: f32| {
        let scaled = value * 255.;
        room = room.min(0.5 - (scaled - scaled.round()).abs());
        scaled.round().clamp(0., 255.)
    };
    let source = [
        to_byte(rgb[0] * alpha),
        to_byte(rgb[1] * alpha),
        to_byte(rgb[2] * alpha),
        to_byte(alpha),
    ];
    let keep = 1. - source[3] / 255.;
    let mut out = [0u8; 4];
    for channel in 0..4 {
        out[channel] = to_byte((source[channel] + pixel[channel] as f32 * keep) / 255.) as u8;
    }
    (out, room)
}

/// `color`'s red, green and blue as gpui's shader computes them (`hsla_to_rgba` in `shaders.wgsl`).
pub(super) fn shader_rgb(color: Hsla) -> [f32; 3] {
    let h = color.h * 6.;
    let c = (1. - (2. * color.l - 1.).abs()) * color.s;
    let x = c * (1. - ((h % 2.) - 1.).abs());
    let m = color.l - c / 2.;
    let [r, g, b] = match h {
        h if (0. ..1.).contains(&h) => [c, x, 0.],
        h if (1. ..2.).contains(&h) => [x, c, 0.],
        h if (2. ..3.).contains(&h) => [0., c, x],
        h if (3. ..4.).contains(&h) => [0., x, c],
        h if (4. ..5.).contains(&h) => [x, 0., c],
        _ => [c, 0., x],
    };
    [r + m, g + m, b + m]
}

/// `bounds` on the device's pixel grid, as one band per row of pixels.
fn snapped(bounds: Bounds<Pixels>, scale: f32) -> Vec<Bounds<Pixels>> {
    let snap = |value: Pixels| (f32::from(value) * scale).round();
    let (left, right) = (snap(bounds.left()) / scale, snap(bounds.right()) / scale);
    let (top, bottom) = (snap(bounds.top()), snap(bounds.bottom()));
    let count = (bottom - top).max(0.) as usize;
    (0..count)
        .map(|row| {
            let y = (top + row as f32) / scale;
            Bounds::from_corners(
                point(px(left), px(y)),
                point(px(right), px((top + row as f32 + 1.) / scale)),
            )
        })
        .collect()
}

thread_local! {
    /// The strip the window's veil leaves out in this frame, in each window. The dock under it marks it as it is laid
    /// out ([`mark`]); the window clears it as it renders ([`clear`]), so a frame without a Code session has none. Every
    /// element is laid out before any paints, so the veil, painted first, reads this frame's strip.
    static STRIPS: RefCell<HashMap<u64, Bounds<Pixels>>> = RefCell::new(HashMap::new());
}

fn window_key(window: &Window) -> u64 {
    window.window_handle().window_id().as_u64()
}

/// Forget the window's strip: call it as the window renders, before anything is laid out.
pub(super) fn clear(window: &Window) {
    STRIPS.with(|strips| strips.borrow_mut().remove(&window_key(window)));
}

/// Marks the strip above its box, as wide as it, for the window's wash and veil to leave out: put it first in the dock's
/// `relative` row, as wide as the transcript over it. Marks nothing unless the foot is split.
pub(super) fn mark(foot: Foot) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            if matches!(foot, Foot::Split { .. }) {
                let strip = Bounds::new(
                    point(bounds.left(), bounds.top() - px(HEIGHT)),
                    size(bounds.size.width, px(HEIGHT)),
                );
                let rows = snapped(strip, window.scale_factor());
                if let (Some(first), Some(last)) = (rows.first(), rows.last()) {
                    let strip = Bounds::from_corners(first.origin, last.bottom_right());
                    STRIPS.with(|strips| strips.borrow_mut().insert(window_key(window), strip));
                }
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// Paint the window's wash or veil with `paint`, everywhere but this frame's strip.
pub(super) fn paint_ground(window: &mut Window, paint: impl Fn(&mut Window)) {
    let strip = STRIPS.with(|strips| strips.borrow().get(&window_key(window)).copied());
    let Some(strip) = strip else {
        return paint(window);
    };
    let room = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
    for part in around(room, strip) {
        window.with_content_mask(Some(ContentMask { bounds: part }), |window| paint(window));
    }
}

/// `room` without `hole`: up to four parts around it.
fn around(room: Bounds<Pixels>, hole: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    let hole = hole.intersect(&room);
    if hole.is_empty() {
        return vec![room];
    }
    let part = |left: Pixels, top: Pixels, right: Pixels, bottom: Pixels| {
        Bounds::from_corners(point(left, top), point(right, bottom))
    };
    [
        part(room.left(), room.top(), room.right(), hole.top()),
        part(room.left(), hole.bottom(), room.right(), room.bottom()),
        part(room.left(), hole.top(), hole.left(), hole.bottom()),
        part(hole.right(), hole.top(), room.right(), hole.bottom()),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect()
}

#[cfg(test)]
#[path = "foot_fade_tests.rs"]
mod tests;
