//! Per-window settings targets. Native controls register their stable registry anchor with the shell's scroll view.

use crate::card_edge::CardEdge;
use crate::found_mark::Style;
use gpui_kit::{component::v_flex, prelude::*, *};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

/// The search anchor of a control drawn only with the signed-in page context.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccountField(pub &'static str);

#[derive(Clone)]
pub struct SettingsFields(Rc<RefCell<State>>);
struct State {
    window: AnyWindowHandle,
    scroll: ScrollHandle,
    entries: HashMap<&'static str, (ScrollAnchor, FocusHandle)>,
    pending: Option<&'static str>,
    generation: u64,
    intent: Option<&'static str>,
    highlighted: Option<(&'static str, Instant)>,
}
impl SettingsFields {
    pub fn new(window: &Window, scroll: ScrollHandle) -> Self {
        Self(Rc::new(RefCell::new(State {
            window: window.window_handle(),
            scroll,
            entries: HashMap::new(),
            pending: None,
            generation: 0,
            intent: None,
            highlighted: None,
        })))
    }
    pub fn focus(&self, id: &'static str, cx: &mut App) -> FocusHandle {
        let mut state = self.0.borrow_mut();
        let scroll = state.scroll.clone();
        state
            .entries
            .entry(id)
            .or_insert_with(|| (ScrollAnchor::for_handle(scroll), cx.focus_handle().tab_stop(true)))
            .1
            .clone()
    }
    /// A place with internal tabs can reveal the requested panel before its row is registered.
    pub fn pending(&self) -> Option<&'static str> {
        self.0.borrow().pending
    }
    /// Take a request for a place, such as a whole tab, that is not one control: no scroll, focus or highlight.
    pub fn take_place(&self, id: &'static str) -> bool {
        let mut state = self.0.borrow_mut();
        if state.pending != Some(id) {
            return false;
        }
        state.pending = None;
        state.intent = None;
        true
    }
    pub fn scroll(&self) -> ScrollHandle {
        self.0.borrow().scroll.clone()
    }
    pub fn request(&self, anchor: &'static str) {
        let mut state = self.0.borrow_mut();
        state.generation = state.generation.wrapping_add(1);
        state.pending = Some(anchor);
        state.intent = Some(anchor);
    }
    /// An explicit exact-field move not yet applied by its deferred layout/focus callback.
    pub fn pending_target(&self) -> Option<&'static str> {
        self.0.borrow().intent
    }
    /// The row a request still waits to draw (`pending`), unlike `pending_target`'s focus intent.
    #[cfg(any(test, feature = "test-support"))]
    pub fn requested_target(&self) -> Option<&'static str> {
        self.0.borrow().pending
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn highlighted_target(&self) -> Option<&'static str> {
        self.0.borrow().highlighted.map(|(id, _)| id)
    }
    /// Play the found mark on `id` again, where it is: no scroll and no focus (Settings › "Mark a found setting" plays
    /// a pick on its own row).
    pub fn replay(&self, id: &'static str, cx: &mut App) {
        let now = cx.background_executor().now();
        let window = {
            let mut state = self.0.borrow_mut();
            state.highlighted = Some((id, now));
            state.window
        };
        refresh_through(window, crate::found_mark::current(cx).timing, cx);
        let _ = window.update(cx, |_, window, _| window.refresh());
    }

    pub fn clear(&self) {
        let mut state = self.0.borrow_mut();
        state.generation = state.generation.wrapping_add(1);
        state.pending = None;
        state.intent = None;
        state.highlighted = None;
    }
    /// Register an exact row. Text fields supply their own focus handle; read-only rows use a neutral row focus.
    pub fn field(&self, id: &'static str, body: impl IntoElement, primary: Option<FocusHandle>, cx: &mut App) -> Div {
        self.shaped_field(id, body, primary, Shape::Row, cx)
    }

    /// `field` for a full-width row of a `card_frame`, at `edge` of its card (`ui::CardEdge`).
    pub fn card_field(
        &self,
        id: &'static str,
        body: impl IntoElement,
        primary: Option<FocusHandle>,
        edge: CardEdge,
        cx: &mut App,
    ) -> Div {
        self.shaped_field(id, body, primary, Shape::CardRow(edge), cx)
    }

    /// `field` for a whole card, or a heading over its card, whose corners have `radius`.
    pub fn card_block_field(
        &self,
        id: &'static str,
        body: impl IntoElement,
        primary: Option<FocusHandle>,
        radius: f32,
        cx: &mut App,
    ) -> Div {
        self.shaped_field(id, body, primary, Shape::Card(radius), cx)
    }

    fn shaped_field(
        &self,
        id: &'static str,
        body: impl IntoElement,
        primary: Option<FocusHandle>,
        shape: Shape,
        cx: &mut App,
    ) -> Div {
        // The executor's clock: the real one in the app, the fake one a test advances.
        let now = cx.background_executor().now();
        let found = crate::found_mark::current(cx);
        let timing = found.timing;
        let length = timing.total();
        let reduce = cx.reduce_motion();
        let (anchor, focus, window, requested, arrival, elsewhere) = {
            let mut state = self.0.borrow_mut();
            let scroll = state.scroll.clone();
            let entry = state
                .entries
                .entry(id)
                .or_insert_with(|| (ScrollAnchor::for_handle(scroll), cx.focus_handle()));
            let (anchor, focus) = entry.clone();
            let requested = state.pending == Some(id);
            if requested {
                state.pending = None;
                state.highlighted = Some((id, now));
            }
            let live = state
                .highlighted
                .filter(|(_, at)| now.saturating_duration_since(*at) < length);
            let arrival = live.filter(|(key, _)| *key == id).map(|(_, at)| at);
            // Another field's arrival, for Step back: this field fades while it plays.
            let elsewhere = live.filter(|(key, _)| *key != id).map(|(_, at)| at);
            (anchor, focus, state.window, requested, arrival, elsewhere)
        };
        if requested {
            let enter_control = primary.is_none();
            let target = primary.unwrap_or_else(|| focus.clone());
            let scroll = anchor.clone();
            let page = self.0.borrow().scroll.clone();
            let state = Rc::downgrade(&self.0);
            let generation = self.0.borrow().generation;
            cx.defer(move |cx| {
                if state
                    .upgrade()
                    .is_none_or(|state| state.borrow().generation != generation)
                {
                    return;
                }

                let _ = window.update(cx, |_, window, cx| {
                    scroll.scroll_to(window, cx);
                    // `scroll_to` applies on the next frame and puts the row's top flush with the view's top. This
                    // one, queued after it, moves the page back down so the title has room above it.
                    let page = page.clone();
                    window.on_next_frame(move |window, _| {
                        let at = page.offset();
                        page.set_offset(point(at.x, with_room(at.y)));
                        window.refresh();
                    });
                    target.focus(window, cx);
                    if enter_control {
                        window.focus_next(cx);
                        if !target.contains_focused(window, cx) {
                            target.focus(window, cx);
                        }
                    }
                    if let Some(state) = state.upgrade() {
                        let mut state = state.borrow_mut();
                        if state.generation == generation {
                            state.intent = None;
                        }
                    }
                    window.refresh();
                });
            });
            refresh_through(window, timing, cx);
        }
        let palette = crate::palette::current(cx);
        // The ring draws outside the row, as a shadow, so the row's text keeps the column's x. A 2 px border would
        // push every setting 2 px right of its section head.
        // In a card, the card clips to a rectangle: the ring draws inside the row instead (`ui::card_focusable`).
        let inset = shape.ring_inside();
        let ring = move || {
            vec![BoxShadow {
                color: palette.muted,
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(2.),
                inset,
            }]
        };
        let row = v_flex()
            .id(SharedString::from(format!("settings-field-{id}")))
            .w_full()
            .min_w(px(0.))
            .track_focus(&focus)
            .tab_group()
            .tab_index(0)
            .tab_stop(false)
            .anchor_scroll(Some(anchor));
        let style = found.style;
        let into = |at: Instant| timing.at(now.saturating_duration_since(at), reduce);
        // Name rises: the field's content rises 4 px into place as it fades in. The row's own style moves, so its
        // element path holds.
        let row = match arrival {
            Some(at) if style == Style::Rise => {
                let (come, _) = into(at);
                row.relative().top(px(RISE * (1. - come))).opacity(come)
            }
            _ => row,
        };
        let row = shape
            .round(row)
            .focus_visible(move |style| style.shadow(ring()))
            .child(body);
        // The arrival draws on a layer beside the row in the tree, not around it: the row and its controls keep one
        // element path when the arrival starts and ends. A control's own focus handle lives in that path's element
        // state, so a wrapper that comes and goes would drop the handle and take the focus the request just gave it.
        // A fill draws behind the row; a line draws over it, so a card's own border cannot hide it.
        let mark = arrival.filter(|_| style != Style::Off).map(|at| {
            let (radii, offset) = shape.trace();
            let ink = palette.foreground;
            let edge = palette.text_3();
            let fill = palette.selected;
            let draw = move |layer: Stateful<Div>, into: Duration| -> Stateful<Div> {
                let (come, shown) = timing.at(into, reduce);
                let line = move |fraction: f32, width: f32, color: Hsla| {
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            crate::found_mark::paint(bounds, radii, offset, fraction, width, color, window)
                        },
                    )
                    .absolute()
                    .inset_0()
                };
                match style {
                    Style::Trace => layer.child(line(come, crate::found_mark::STROKE, ink.opacity(shown))),
                    Style::Edge => layer.child(line(1., 1., edge.opacity(come * shown))),
                    Style::Fill | Style::Rise => layer.bg(fill.opacity(come * shown)),
                    // Step back draws nothing here: the other fields fade. The layer still runs the animation, so
                    // the view draws each frame.
                    Style::StepBack | Style::Off => layer,
                }
            };
            let layer = shape.round(
                div()
                    .id(SharedString::from(format!("settings-arrival-{id}")))
                    .absolute()
                    .inset_0(),
            );
            // Under less motion GPUI ends a one-shot animation at once, so the layer reads the clock itself and the
            // timers above draw the frames that change it.
            if reduce {
                return draw(layer, now.saturating_duration_since(at)).into_any_element();
            }
            let total = length.as_secs_f32();
            layer
                .with_animation(
                    ElementId::NamedInteger(format!("settings-arrival-{id}").into(), arrival_id(at)),
                    Animation::new(length),
                    move |layer, t| draw(layer, Duration::from_secs_f32(t * total)),
                )
                .into_any_element()
        });
        let behind = matches!(style, Style::Fill | Style::Rise);
        let (under, over) = if behind { (mark, None) } else { (None, mark) };
        // Step back: every other field fades to `STEP_BACK` while the found one plays.
        let stepped = match elsewhere {
            Some(at) if style == Style::StepBack => {
                let (come, shown) = into(at);
                1. - (1. - STEP_BACK) * come * shown
            }
            _ => 1.,
        };
        div()
            .relative()
            .w_full()
            .min_w(px(0.))
            .opacity(stepped)
            .children(under)
            .child(row)
            .children(over)
    }
}

/// One frame when the held mark would start to fade (under less motion it goes then), and one when it ends, so a
/// field drawn in another view never keeps a stale mark.
fn refresh_through(window: AnyWindowHandle, timing: crate::found_mark::Timing, cx: &mut App) {
    let shown = timing.draw + timing.hold;
    let length = timing.total();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(shown).await;
        let _ = window.update(cx, |_, window, _| window.refresh());
        cx.background_executor().timer(length - shown).await;
        let _ = window.update(cx, |_, window, _| window.refresh());
    })
    .detach();
}

/// The room left above a row that a setup link or a search result scrolls to, as above a page's title
/// (`SETTINGS_TOP`), so the bar over the page does not cut the title's top edge.
const TITLE_ROOM: f32 = 28.;

/// The scroll offset (zero at the top, negative below it) once `TITLE_ROOM` is given back: never above the top.
fn with_room(offset: Pixels) -> Pixels {
    (offset + px(TITLE_ROOM)).min(px(0.))
}

/// How far a found field's content rises into place under Name rises (px).
const RISE: f32 = 4.;
/// How far the other fields fade under Step back.
const STEP_BACK: f32 = 0.4;

/// How a field's fill and ring take their shape.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    /// A row of its own on the page: rounded as a control, the ring outside.
    Row,
    /// A full-width row of a `card_frame`: the corners it shares with the card, the ring inside.
    CardRow(CardEdge),
    /// A whole card, or a heading over its card: the card's corners, the ring outside.
    Card(f32),
}

impl Shape {
    fn ring_inside(self) -> bool {
        matches!(self, Shape::CardRow(_))
    }

    /// The found mark's corners and how far out of the field its line runs (`found_mark::outline`). A row's line
    /// runs 1 px outside it, as its focus ring does, so it keeps off the row's text. A card clips its rows to a
    /// rectangle, so a card row's line runs 1 px inside. A whole card's line runs over its own 1 px border.
    fn trace(self) -> (crate::found_mark::Radii, f32) {
        use crate::found_mark::Radii;
        match self {
            Shape::Row => (Radii::all(crate::tokens::radius::CONTROL), 1.),
            Shape::CardRow(edge) => {
                let corners = edge.corners(crate::card_edge::CARD_ROW_RADIUS);
                (
                    Radii {
                        top_left: corners.top_left.into(),
                        top_right: corners.top_right.into(),
                        bottom_right: corners.bottom_right.into(),
                        bottom_left: corners.bottom_left.into(),
                    },
                    -1.,
                )
            }
            Shape::Card(radius) => (Radii::all(radius), -0.75),
        }
    }

    fn round(self, row: Stateful<Div>) -> Stateful<Div> {
        match self {
            Shape::Row => row.rounded(px(crate::tokens::radius::CONTROL)),
            Shape::CardRow(edge) => crate::card_edge::card_edge(row, edge),
            Shape::Card(radius) => row.rounded(px(radius)),
        }
    }
}

/// One arrival's animation, by its start: the next request on the same row plays again.
fn arrival_id(at: Instant) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    at.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod arrival_tests {
    use super::{Shape, with_room};
    use crate::card_edge::CardEdge;
    use gpui_kit::px;

    #[test]
    fn a_row_scrolled_to_keeps_room_above_it_and_never_passes_the_top() {
        assert_eq!(
            with_room(px(-400.)),
            px(-372.),
            "the row sits below the top, not flush with it"
        );
        assert_eq!(with_room(px(-10.)), px(0.), "near the top, the page stays at the top");
        assert_eq!(with_room(px(0.)), px(0.));
    }

    #[test]
    fn a_row_traces_outside_and_a_card_row_inside() {
        let (_, row) = Shape::Row.trace();
        let (radii, card_row) = Shape::CardRow(CardEdge::TOP).trace();
        let (_, card) = Shape::Card(12.).trace();
        assert!(row > 0., "a row's line keeps off its text, as its focus ring does");
        assert!(card_row < 0., "a card clips its rows, so the line draws inside");
        assert!(card < 0., "a card's line runs over its own border");
        assert_eq!(radii.bottom_left, 0., "a top row is square where it meets the next row");
        assert!(radii.top_left > 0.);
    }
}
