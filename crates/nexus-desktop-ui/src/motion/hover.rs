//! Hover and press feedback that fades instead of switching. GPUI's `.hover()` style changes in the frame the pointer
//! crosses the edge, so a pointer that runs down a list flashes each row in turn.
//!
//! - [`HoverFade::hover_fade`] on an element with an id: its `.hover()`, `.active()` and focus styles fade
//!   (background, border colour, text colour, opacity), quickly in and a little slower out. It is GPUI's
//!   `style_transition` (a Nexus patch, `vendor/README.md`) with the app's springs.
//! - [`hover_fill`]: a fill painted under a row's content, for a row that draws its own hover.
//!
//! ```ignore
//! div().id("row").hover(|s| s.bg(palette.hover)).active(|s| s.bg(palette.selected)).hover_fade()
//! ```
// Moved from the app, whose lints did not include this one; kept as written.
#![allow(clippy::field_reassign_with_default)]

use gpui_kit::{
    App, Bounds, Corners, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, IntoElement, LayoutId, MouseMoveEvent, Pixels, Position, Style, Window, fill, px,
};

use super::spring;
use super::value::MotionState;

/// The fill of a row under the pointer, `color` with corners of `radius`, fading in and out.
pub fn hover_fill(id: impl Into<ElementId>, color: Hsla, radius: f32) -> HoverFill {
    HoverFill {
        id: id.into(),
        color,
        radius: px(radius),
    }
}

pub struct HoverFill {
    id: ElementId,
    color: Hsla,
    radius: Pixels,
}

/// Adds [`hover_fade`](HoverFade::hover_fade) to every interactive element with an id.
pub trait HoverFade: gpui_kit::StatefulInteractiveElement + Sized {
    /// Fade this element's `.hover()`, `.active()` and focus styles in on [`spring::HOVER_IN`] and out on
    /// [`spring::HOVER_OUT`], instead of switching them. The element needs an id.
    fn hover_fade(self) -> Self {
        let slow = super::slow_motion();
        self.style_transition(gpui_kit::StyleTransition::new(
            spring::HOVER_IN.response * slow,
            spring::HOVER_OUT.response * slow,
        ))
    }
}

impl<E: gpui_kit::StatefulInteractiveElement> HoverFade for E {}

impl IntoElement for HoverFill {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for HoverFill {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.position = Position::Absolute;
        style.inset.top = px(0.).into();
        style.inset.left = px(0.).into();
        style.inset.bottom = px(0.).into();
        style.inset.right = px(0.).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        // A plain hitbox: it takes no clicks from the row, and the row's content over it does not hide it.
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = cx.background_executor().now();
        let hovered = hitbox.is_hovered(window);
        let reduced = cx.reduce_motion();
        let (value, moving) = window.with_element_state(id.unwrap(), |state: Option<MotionState<f32>>, _| {
            let (target, spring) = if hovered {
                (1., spring::HOVER_IN)
            } else {
                (0., spring::HOVER_OUT)
            };
            let mut state = state.unwrap_or_else(|| MotionState::new(target, now));
            state.set(target, spring, now);
            (state.sample_or_jump(now, reduced), state)
        });
        let value = value.clamp(0., 1.);
        if value > 0. {
            let color = Hsla {
                a: self.color.a * value,
                ..self.color
            };
            window.paint_quad(fill(bounds, color).corner_radii(Corners::all(self.radius)));
        }
        if moving {
            window.request_animation_frame();
        }
        // Draw again when the pointer crosses the edge, as `.hover()` does.
        let hitbox = hitbox.clone();
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, _| {
            if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) != hovered {
                window.refresh();
            }
        });
    }
}

#[cfg(test)]
#[path = "hover_tests.rs"]
mod tests;
