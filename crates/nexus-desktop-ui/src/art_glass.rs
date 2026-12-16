//! Frosted glass on the new session's art. GPUI has no backdrop blur, so a panel on the art draws a blurred copy of the
//! art's part under it, then its own fill. The art (the app's `workspace/backdrop.rs`) records what it drew in each
//! paint with [`set`], or [`clear`] with no art, and the panels after it paint from that record.

use std::cell::RefCell;
use std::sync::Arc;

use gpui_kit::*;

/// What the art drew in this paint, for the frosted panels after it: where the whole art sits, its blurred copy, the
/// veil and the vignette. None while there is no art, or it is not built yet.
pub struct Drawn {
    pub cover: Bounds<Pixels>,
    pub frost: Arc<RenderImage>,
    pub veil: Hsla,
    pub vignette: (Bounds<Pixels>, Arc<RenderImage>),
}

thread_local! {
    static DRAWN: RefCell<Option<Drawn>> = const { RefCell::new(None) };
}

/// Record what the art drew in this paint, for the panels painted after it.
pub fn set(drawn: Drawn) {
    DRAWN.with(|cell| *cell.borrow_mut() = Some(drawn));
}

/// No art in this paint: the panels after it paint their plain fill.
pub fn clear() {
    DRAWN.with(|cell| cell.borrow_mut().take());
}

/// The blurred art under `bounds`, with the veil and the vignette as the window has them. False with no art drawn.
pub fn paint(bounds: Bounds<Pixels>, corners: Corners<Pixels>, window: &mut Window) -> bool {
    let drawn = DRAWN.with(|drawn| {
        drawn
            .borrow()
            .as_ref()
            .map(|drawn| (drawn.cover, drawn.frost.clone(), drawn.veil, drawn.vignette.clone()))
    });
    let Some((art, image, veil, (shade, oval))) = drawn else {
        return false;
    };
    let _ = window.paint_image(bounds, art, corners, image, 0, false);
    if veil.a > 0. {
        window.paint_quad(fill(bounds, veil).corner_radii(corners));
    }
    let _ = window.paint_image(bounds, shade, corners, oval, 0, false);
    true
}

/// Frosted glass under a panel on the art: the blurred art under it, the veil and the vignette as the screen has them,
/// then `tint`. With no art drawn, only `tint`, opaque. The glass covers the panel's own border, so it draws `ring` as
/// the 1px border over its edge: a glass inset by the border would leave a dark seam between the two, where its
/// softened edge shows the art through.
pub fn frost(radius: f32, tint: Hsla, ring: Option<Hsla>) -> impl IntoElement {
    frost_or(radius, tint, ring, None)
}

/// [`frost`], with `plain` as the fill where no art is drawn instead of the tint made opaque: a see-through window's
/// tier (`frost::Tiers`), so the control follows the Transparency setting off the art too.
pub fn frost_or(radius: f32, tint: Hsla, ring: Option<Hsla>, plain: Option<Hsla>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let corners = Corners::all(px(radius));
            if paint(bounds, corners, window) {
                window.paint_quad(fill(bounds, tint).corner_radii(corners));
            } else {
                window.paint_quad(fill(bounds, plain.unwrap_or(Hsla { a: 1., ..tint })).corner_radii(corners));
            }
            if let Some(ring) = ring {
                window.paint_quad(quad(
                    bounds,
                    corners,
                    transparent_black(),
                    px(1.),
                    ring,
                    BorderStyle::Solid,
                ));
            }
        },
    )
    .absolute()
    .inset_0()
}
