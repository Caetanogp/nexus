//! The chat's composer drawn cached, at the height it last measured. GPUI draws every view on the path from a changed
//! view up to the window, so a streamed token draws the main area again around the transcript. Without this, the
//! composer laid out and painted again on every token, about half of such a frame.
//!
//! A cached view's size cannot follow its content: GPUI lays it out from a fixed style, before it draws. So the
//! composer measures its own height each time it draws (`Sizing`), and `CachedComposer` draws it:
//! - cached at that height on a frame where the composer did not change (a token, the title, the sidebar);
//! - laid out on its own on a frame where it, or a view inside it, changed (a key, a caret blink, an animation, a
//!   change to the Workspace, which it observes), or where the window draws every view again (a resize). Its height
//!   then follows its content in the same frame, as before;
//! - as a plain child before it ever drew, when its width is not known yet.
//!
//! A changed frame lays the composer out on its own, at the width it last drew at, as GPUI lays out a cached view. GPUI
//! snaps each box to device pixels from where it lies in the window. Laid out in place, the composer's parts snap from
//! its unsnapped corner; laid out on its own, from its snapped one. At a fractional display scale the two can put a
//! centered icon (the "+", the mic) a pixel apart, and it shook as changed and cached frames took turns.
//!
//! Only the main area's width can change under a cached composer with nothing in it told (a pane that opens without
//! a Workspace change). If its text wraps to a new height then, the composer asks for one more frame to fit it.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::*;

/// How far apart the composer's height may round between its own layout and its place, and still count as the same.
const ROUNDING: Pixels = px(1.);

/// The composer's height as it last drew, the height it was laid out at when it drew cached, and the width of its
/// place as it last drew.
#[derive(Default)]
pub struct Sizing {
    measured: Cell<Option<Pixels>>,
    cached_at: Cell<Option<Pixels>>,
    width: Cell<Option<Pixels>>,
}

impl Sizing {
    /// The composer drew at `height`. True when it drew cached at another height, so it must draw again to fit. A
    /// cached layout answers once: the composer also draws as a plain child (the new chat's screen), and a draw there
    /// must not ask again.
    ///
    /// Laid out on its own, its height may round a pixel apart from its height in place. Within that, the height it
    /// drew in place stays: taking the other would resize the cached layout, and the two would trade every frame.
    pub fn measured(&self, height: Pixels) -> bool {
        match self.cached_at.take() {
            Some(at) if (at - height).abs() <= ROUNDING => false,
            Some(_) => {
                self.measured.set(Some(height));
                true
            }
            None => {
                self.measured.set(Some(height));
                false
            }
        }
    }

    /// The height to draw it cached at, if it has drawn.
    fn height(&self) -> Option<Pixels> {
        self.measured.get()
    }
}

/// The composer's view, cached when it did not change (see the module's note).
pub struct CachedComposer {
    view: AnyView,
    sizing: Rc<Sizing>,
    marks: Rc<nexus_desktop_ui::composer_marks::Marks>,
}

impl CachedComposer {
    pub fn new(view: AnyView, sizing: Rc<Sizing>, marks: Rc<nexus_desktop_ui::composer_marks::Marks>) -> Self {
        CachedComposer { view, sizing, marks }
    }
}

/// The composer drawn as a plain child, where it draws its own looping marks (`composer_marks.rs`). It says so as it
/// lays out, just before the composer draws: a view that only builds it and drops it changes nothing.
pub struct PlainComposer {
    view: AnyView,
    marks: Rc<nexus_desktop_ui::composer_marks::Marks>,
}

impl PlainComposer {
    pub fn new(view: AnyView, marks: Rc<nexus_desktop_ui::composer_marks::Marks>) -> Self {
        PlainComposer { view, marks }
    }
}

impl IntoElement for PlainComposer {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for PlainComposer {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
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
    ) -> (LayoutId, AnyElement) {
        self.marks.set_overlaid(false);
        let mut element = self.view.clone().into_any_element();
        (element.request_layout(window, cx), element)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        element: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        element: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

/// The style a cached composer lays out with: the full width, at its last height.
fn cached_style(height: Pixels) -> StyleRefinement {
    let mut style = StyleRefinement::default();
    style.size.width = Some(relative(1.).into());
    style.size.height = Some(height.into());
    style.flex_shrink = Some(0.);
    style
}

impl IntoElement for CachedComposer {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

/// How a cached composer laid its view out this frame.
pub enum Laid {
    /// In its place: cached at a fixed height, or a plain child before it ever drew.
    InPlace(AnyElement),
    /// On its own, at the width it last drew at: its size then.
    Alone(AnyElement, Size<Pixels>),
}

/// Lays the composer's view out on its own at `width`, as GPUI lays out a cached view, and gives its size.
fn lay_out_alone(view: &AnyView, width: Pixels, window: &mut Window, cx: &mut App) -> (AnyElement, Size<Pixels>) {
    let mut element = view.clone().into_any_element();
    let laid = element.layout_as_root(
        size(AvailableSpace::Definite(width), AvailableSpace::MaxContent),
        window,
        cx,
    );
    (element, laid)
}

impl Element for CachedComposer {
    type RequestLayoutState = Laid;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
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
    ) -> (LayoutId, Laid) {
        // A composer last drawn elsewhere drew its looping marks itself; here it leaves them to their view.
        self.marks.set_overlaid(true);
        let changed =
            window.is_view_dirty(self.view.entity_id()) || window.is_refreshing() || !self.marks.drawn_as_placed();
        match (self.sizing.height(), self.sizing.width.get()) {
            (Some(height), _) if !changed => {
                self.sizing.cached_at.set(Some(height));
                let mut element = self.view.clone().cached(cached_style(height)).into_any_element();
                (element.request_layout(window, cx), Laid::InPlace(element))
            }
            // Changed: laid out on its own, so its parts snap to the pixels a cached frame snaps them to.
            (_, Some(width)) => {
                self.sizing.cached_at.set(None);
                let (element, laid) = lay_out_alone(&self.view, width, window, cx);
                let mut style = Style::default();
                style.refine(&cached_style(laid.height));
                (window.request_layout(style, None, cx), Laid::Alone(element, laid))
            }
            _ => {
                self.sizing.cached_at.set(None);
                let mut element = self.view.clone().into_any_element();
                (element.request_layout(window, cx), Laid::InPlace(element))
            }
        }
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.sizing.width.set(Some(bounds.size.width));
        match laid {
            Laid::InPlace(element) => {
                element.prepaint(window, cx);
            }
            Laid::Alone(element, size) => {
                if size.width != bounds.size.width {
                    // Its place changed width with nothing in it told (a pane opened): lay it out again at the new
                    // width. If its text wrapped to a new height, it asks for one more frame to fit, as when cached.
                    self.sizing.cached_at.set(Some(bounds.size.height));
                    let (fresh, fit) = lay_out_alone(&self.view, bounds.size.width, window, cx);
                    *element = fresh;
                    *size = fit;
                }
                element.prepaint_at(bounds.origin, window, cx);
            }
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        laid: &mut Laid,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        match laid {
            Laid::InPlace(element) | Laid::Alone(element, _) => element.paint(window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn a_composer_drawn_cached_at_another_height_asks_for_one_frame() {
        let sizing = Sizing::default();
        assert!(!sizing.measured(px(120.)), "drawn as a plain child: nothing to fit");
        sizing.cached_at.set(Some(px(120.)));
        assert!(!sizing.measured(px(120.)), "cached at the height it drew");
        sizing.cached_at.set(Some(px(120.)));
        assert!(
            sizing.measured(px(140.)),
            "its text wrapped under a cached layout: one more frame"
        );
        assert_eq!(sizing.height(), Some(px(140.)));
        assert!(
            !sizing.measured(px(140.)),
            "that frame draws it as a plain child: it does not ask again"
        );
        sizing.cached_at.set(Some(px(140.)));
        assert!(
            !sizing.measured(px(140.5)),
            "half a pixel of rounding is the same height"
        );
        assert_eq!(sizing.height(), Some(px(140.)), "and keeps the height it drew in place");
    }
}
