//! The chat composer's looping marks, painted by a view of their own: the activity pill's breathing dot and Stop's
//! turning arc. An animation draws the view it sits in again on each tick, and GPUI draws every view above it too. So
//! a mark inside the composer drew the whole composer up to 30 times a second while a chat answered, and the composer
//! could not stay cached (`composer_cache.rs`).
//!
//! In the chat's dock the composer leaves each mark's place empty and notes where it is (`Marks::place`). `MarksView`
//! sits beside the composer and paints the marks there, on their clock: a tick draws this small view and the window
//! around it, and the composer keeps its cached layout and paint. Everywhere else, and with motion reduced, the
//! composer draws its marks itself, as before.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::*;

/// Stop's arc turns once in this time (`composer::stop_ring`).
pub const ARC_TURN: Duration = Duration::from_millis(1100);

/// Which looping mark a place is for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    /// The activity pill's dot, breathing (`motion::BREATHE`).
    Dot,
    /// Stop's arc, turning (`ARC_TURN`).
    Arc,
}

/// Where a mark sits, as the composer drew its place: its box, its clip, its opacity and its color.
#[derive(Clone, Copy)]
struct Place {
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    opacity: f32,
    tone: Hsla,
}

/// The composer's marks, shared by the composer's view and `MarksView`.
#[derive(Default)]
pub struct Marks {
    /// Whether the composer is in the chat's dock, beside `MarksView`, so it leaves the marks to it.
    overlaid: Cell<bool>,
    /// Whether the composer last drew its marks' places (true) or the marks themselves (false).
    drawn_overlaid: Cell<Option<bool>>,
    dot: Cell<Option<Place>>,
    arc: Cell<Option<Place>>,
}

impl Marks {
    /// The composer is placed in the chat's dock (true) or anywhere else (false).
    pub fn set_overlaid(&self, overlaid: bool) {
        self.overlaid.set(overlaid);
    }

    /// Whether the composer leaves its looping marks to `MarksView` on this draw.
    pub fn overlaid(&self) -> bool {
        self.overlaid.get()
    }

    /// Whether the composer's last draw matches where it is placed now. A cached composer that drew its own marks, or
    /// only their places, must draw again when that changes.
    pub fn drawn_as_placed(&self) -> bool {
        self.drawn_overlaid.get() == Some(self.overlaid.get())
    }

    /// The composer starts a draw: the places it notes in it replace the last ones.
    pub fn begin(&self) {
        self.drawn_overlaid.set(Some(self.overlaid.get()));
        self.dot.set(None);
        self.arc.set(None);
    }

    fn slot(&self, mark: Mark) -> &Cell<Option<Place>> {
        match mark {
            Mark::Dot => &self.dot,
            Mark::Arc => &self.arc,
        }
    }

    /// An empty box where `mark` goes: it notes its place, its clip and its opacity as it is laid out, and
    /// `MarksView` paints the mark there. `content` sizes and places the box as the mark's own element would.
    pub fn place(self: &Rc<Self>, mark: Mark, tone: Hsla, content: Div) -> Div {
        let marks = self.clone();
        content.child(
            canvas(
                move |bounds, window, _| {
                    marks.slot(mark).set(Some(Place {
                        bounds,
                        mask: window.content_mask(),
                        opacity: window.element_opacity(),
                        tone,
                    }))
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
    }

    /// Whether `mark` has a place on screen, for the tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn placed(&self, mark: Mark) -> Option<Bounds<Pixels>> {
        self.slot(mark).get().map(|place| place.bounds)
    }
}

/// The view that paints the composer's looping marks where it noted them (see the module's note).
pub struct MarksView {
    marks: Rc<Marks>,
    /// The marks' clock.
    since: Instant,
    /// A tick is already on its way.
    ticking: Rc<Cell<bool>>,
}

impl MarksView {
    pub fn new(marks: Rc<Marks>) -> Self {
        MarksView {
            marks,
            since: Instant::now(),
            ticking: Rc::new(Cell::new(false)),
        }
    }
}

impl Render for MarksView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The places are noted while the composer lays out, after this render: the element reads them as it paints.
        MarksPainter {
            marks: self.marks.clone(),
            at: self.since.elapsed(),
            ticking: self.ticking.clone(),
            view: cx.weak_entity(),
        }
    }
}

/// The opacity of the breathing dot `at` its clock, as `composer::render_activity` animates it.
pub fn breath(at: Duration) -> f32 {
    let delta = (at.as_secs_f32() / crate::motion::BREATHE.as_secs_f32()).fract();
    pulsating_between(0.62, 1.0)(delta)
}

/// How far round Stop's arc is `at` its clock, as a share of a turn.
pub fn turn(at: Duration) -> f32 {
    (at.as_secs_f32() / ARC_TURN.as_secs_f32()).fract()
}

struct MarksPainter {
    marks: Rc<Marks>,
    at: Duration,
    ticking: Rc<Cell<bool>>,
    view: WeakEntity<MarksView>,
}

impl IntoElement for MarksPainter {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for MarksPainter {
    type RequestLayoutState = ();
    type PrepaintState = Vec<(AnyElement, ContentMask<Pixels>)>;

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
    ) -> (LayoutId, ()) {
        // Nothing in the layout: the marks are painted over the composer's places.
        let style = Style {
            position: Position::Absolute,
            ..Default::default()
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let mut painted = Vec::new();
        for mark in [Mark::Dot, Mark::Arc] {
            let Some(place) = self.marks.slot(mark).get() else {
                continue;
            };
            let element = match mark {
                Mark::Dot => div()
                    .size_full()
                    .rounded_full()
                    .bg(place.tone)
                    .opacity(place.opacity * breath(self.at)),
                Mark::Arc => div().size_full().opacity(place.opacity).child(
                    svg()
                        .path(crate::assets::STOP_ARC)
                        .size_full()
                        .text_color(place.tone)
                        .with_transformation(Transformation::rotate(percentage(turn(self.at)))),
                ),
            };
            let mut element = element.into_any_element();
            window.with_content_mask(Some(place.mask), |window| {
                element.layout_as_root(place.bounds.size.map(AvailableSpace::Definite), window, cx);
                element.prepaint_at(place.bounds.origin, window, cx);
            });
            painted.push((element, place.mask));
        }
        // The next tick, on the marks' own clock (`motion::LOOP_FPS`), as a capped GPUI animation asks for it.
        if !painted.is_empty() && !self.ticking.replace(true) {
            let ticking = self.ticking.clone();
            let view = self.view.clone();
            let interval = Duration::from_secs_f32(1. / crate::motion::LOOP_FPS);
            window
                .spawn(cx, async move |cx| {
                    cx.background_executor().timer(interval).await;
                    ticking.set(false);
                    if let Err(error) = view.update(cx, |_, cx| cx.notify()) {
                        eprintln!("nexus-desktop-gpui: the composer's marks had no view to tick: {error}");
                    }
                })
                .detach();
        }
        painted
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        painted: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (element, mask) in painted {
            window.with_content_mask(Some(*mask), |window| element.paint(window, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn the_marks_keep_the_composers_clock_shapes() {
        let quarter = crate::motion::BREATHE / 4;
        assert!(
            (breath(quarter) - 1.0).abs() < 0.01,
            "the dot is full a quarter into a breath"
        );
        assert!(
            (breath(quarter * 3) - 0.62).abs() < 0.01,
            "and faintest three quarters in"
        );
        assert_eq!(turn(Duration::ZERO), 0.);
        assert!(
            (turn(ARC_TURN / 4) - 0.25).abs() < 0.001,
            "the arc turns a quarter in a quarter turn's time"
        );
        assert!(turn(ARC_TURN + ARC_TURN / 2) < 0.51, "and starts again each turn");
    }

    #[::core::prelude::v1::test]
    fn a_draw_matches_where_the_composer_is_placed() {
        let marks = Marks::default();
        assert!(!marks.drawn_as_placed(), "not drawn yet");
        marks.set_overlaid(true);
        marks.begin();
        assert!(marks.drawn_as_placed());
        marks.set_overlaid(false);
        assert!(
            !marks.drawn_as_placed(),
            "moved out of the dock: it draws its own marks again"
        );
    }
}
