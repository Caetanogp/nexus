//! Things that enter and leave: menus, popovers, cues, list rows. GPUI draws only what the view's state says, so a
//! menu closed in the state is gone in the same frame. [`presence`] keeps a closed one on screen while it leaves, and
//! its caller draws it once more each frame, fading out.
//!
//! Each opening has a progress, 0 (gone) to 1 (shown), on a spring: in on [`spring::UI`], out on [`spring::EXIT`].
//! Closing half way through the entrance turns it around from where it is, and opening again while it leaves turns it
//! back: no blink, no restart.
//!
//! The record is per view and key, kept here rather than in each menu's state, so a menu's `bool` or `Option` stays
//! as it is: the caller asks with what it has, and gets what to draw.
//!
//! ```ignore
//! // A menu: open while `self.menu_open`, leaving for a moment after.
//! .when_some(motion::presence("attach-menu", self.menu_open, cx), |frame, phase| {
//!     frame.child(phase.menu("attach-menu", -4., render_menu()))
//! })
//!
//! // A list whose rows enter and leave: a removed row stays in its place, folding away, so the rows under it glide.
//! for (id, row, phase) in motion::keyed("sessions", rows.iter().map(|r| (r.id.clone(), r.clone())), cx) {
//!     list = list.child(phase.row(("session", id), render_row(&row)));
//! }
//! ```

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, ElementId, EntityId, IntoElement, SharedString, Styled, canvas, div, px};

use super::reveal::fold;
use super::spring;
use super::value::{MotionState, Spring};

/// What to draw of a thing that enters and leaves, now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Phase {
    /// The opening's number: the same while it is shown and while it leaves, and new after it has gone.
    pub epoch: usize,
    /// How far in it is: 0 gone, 1 fully shown.
    pub progress: f32,
    leaving: bool,
    moving: bool,
}

#[derive(Clone, Copy, Debug)]
struct Shown {
    open: bool,
    progress: MotionState<f32>,
    epoch: usize,
}

/// How a thing moves in and out.
#[derive(Clone, Copy, Debug)]
struct Springs {
    enter: Spring,
    exit: Spring,
}

const MENU: Springs = Springs {
    enter: spring::UI,
    exit: spring::EXIT,
};

/// Below this a leaving thing is invisible: it has gone.
const GONE: f32 = 0.01;

thread_local! {
    static SHOWN: RefCell<HashMap<(EntityId, SharedString), Shown>> = RefCell::default();
    /// What [`presence_of`]'s menus showed last, to draw them leaving after their state has let go of it.
    static LAST: RefCell<HashMap<(EntityId, SharedString), Box<dyn Any>>> = RefCell::default();
    /// [`keyed`]'s lists.
    static LISTS: RefCell<HashMap<(EntityId, SharedString), Box<dyn Any>>> = RefCell::default();
    /// The last opening's number, shared by every key: a record goes once it has left, and its next opening still
    /// gets an id no earlier opening used.
    static EPOCH: Cell<usize> = const { Cell::new(0) };
}

fn next_epoch() -> usize {
    EPOCH.with(|epoch| {
        let next = epoch.get().wrapping_add(1);
        epoch.set(next);
        next
    })
}

/// What changed for one key between two asks. `fresh` numbers a new opening; `entering` says whether a new opening
/// enters from nothing or is simply there (a list's first draw). A thing that has left keeps no record.
fn step(
    shown: Option<Shown>,
    open: bool,
    now: Instant,
    reduced: bool,
    springs: Springs,
    entering: bool,
    fresh: impl FnOnce() -> usize,
) -> (Option<Shown>, Option<Phase>) {
    let mut shown = match (shown, open) {
        (None, false) => return (None, None),
        (None, true) => Shown {
            open: true,
            progress: MotionState::new(if entering { 0. } else { 1. }, now),
            epoch: fresh(),
        },
        (Some(shown), _) => shown,
    };
    shown.open = open;
    let (target, spring) = if open { (1., springs.enter) } else { (0., springs.exit) };
    shown.progress.set(target, spring, now);
    let (progress, moving) = shown.progress.sample_or_jump(now, reduced);
    if !open && (!moving || progress <= GONE) {
        return (None, None);
    }
    let phase = Phase {
        epoch: shown.epoch,
        progress: progress.clamp(0., 1.),
        leaving: !open,
        moving,
    };
    (Some(shown), Some(phase))
}

/// Whether to draw the menu `key` of this view, which its state says is `open` or not. A menu that just closed
/// answers a leaving [`Phase`] until it has faded out.
pub fn presence<V: 'static>(key: impl Into<SharedString>, open: bool, cx: &mut Context<V>) -> Option<Phase> {
    presence_with(key, open, MENU, cx)
}

/// [`presence`] for a thing that leaves in about `out` rather than a menu's time (a cue leaves in
/// [`super::UI_EXIT`]).
pub fn presence_for<V: 'static>(
    key: impl Into<SharedString>,
    open: bool,
    out: Duration,
    cx: &mut Context<V>,
) -> Option<Phase> {
    let springs = Springs {
        enter: spring::UI,
        exit: Spring::lasting(out),
    };
    presence_with(key, open, springs, cx)
}

fn presence_with<V: 'static>(
    key: impl Into<SharedString>,
    open: bool,
    springs: Springs,
    cx: &mut Context<V>,
) -> Option<Phase> {
    let key = (cx.entity_id(), key.into());
    let now = cx.background_executor().now();
    let reduced = cx.reduce_motion();
    let (before, phase) = SHOWN.with(|shown| {
        let mut shown = shown.borrow_mut();
        let before = shown.get(&key).copied();
        if before.is_none() && !open {
            return (None, None);
        }
        let (next, phase) = step(before, open, now, reduced, springs, true, next_epoch);
        match next {
            Some(next) => shown.insert(key.clone(), next),
            None => shown.remove(&key),
        };
        (before, phase)
    });
    // The first frame of leaving: a frame after it should have gone, so the record is dropped even when the caller
    // draws nothing that asks for frames.
    if before.is_some_and(|before| before.open) && phase.is_some_and(|phase| phase.leaving) {
        notify_after(settle_time(springs.exit), cx);
    }
    phase
}

fn settle_time(spring: Spring) -> Duration {
    Duration::from_secs_f32(spring.response * 1.2) + Duration::from_millis(16)
}

fn notify_after<V: 'static>(after: Duration, cx: &mut Context<V>) {
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(after).await;
        if let Err(error) = this.update(cx, |_, cx| cx.notify()) {
            log::debug!("presence: the view went before its leaving ended: {error}");
        }
    })
    .detach();
}

/// [`presence`] for a menu whose state is an `Option` of what it shows (a page, a row's id): while it leaves, the
/// value it showed last.
pub fn presence_of<V: 'static, T: Clone + 'static>(
    key: impl Into<SharedString>,
    value: Option<T>,
    cx: &mut Context<V>,
) -> Option<(Phase, T)> {
    presence_of_for(key, value, super::MENU_OUT, cx)
}

/// [`presence_of`] for a thing that leaves in about `out` (a setup line leaves in [`super::UI_EXIT`]).
pub fn presence_of_for<V: 'static, T: Clone + 'static>(
    key: impl Into<SharedString>,
    value: Option<T>,
    out: Duration,
    cx: &mut Context<V>,
) -> Option<(Phase, T)> {
    let key = key.into();
    let slot = (cx.entity_id(), key.clone());
    let open = value.is_some();
    let Some(phase) = presence_for(key, open, out, cx) else {
        // Gone (or never shown): forget what it showed.
        LAST.with(|last| last.borrow_mut().remove(&slot));
        return None;
    };
    LAST.with(|last| {
        let mut last = last.borrow_mut();
        match value {
            Some(value) => {
                last.insert(slot, Box::new(value.clone()));
                Some((phase, value))
            }
            None => {
                let value = last.get(&slot)?.downcast_ref::<T>()?.clone();
                Some((phase, value))
            }
        }
    })
}

/// One list's record: its order last time, and each item's presence and last value.
struct List<K, T> {
    order: Vec<K>,
    items: HashMap<K, (Shown, T)>,
}

/// Merge a list's last order with its new one: the new items in their order, and each removed item right after the
/// item that came before it last time (or first), so it leaves from where it was.
fn merged<K: Clone + Eq + Hash>(before: &[K], now: &[K]) -> Vec<K> {
    let present: HashSet<&K> = now.iter().collect();
    let mut out: Vec<K> = now.to_vec();
    let mut anchor: Option<K> = None;
    for key in before {
        if present.contains(key) {
            anchor = Some(key.clone());
            continue;
        }
        let at = anchor
            .as_ref()
            .and_then(|anchor| out.iter().position(|k| k == anchor))
            .map_or(0, |i| i + 1);
        out.insert(at, key.clone());
        anchor = Some(key.clone());
    }
    out
}

/// A list's presence: each item with what to draw of it. The first time a list is drawn its items sit still; after
/// that a new item enters and a removed one stays in its place while it leaves, with the value it had last. Draw each
/// with [`Phase::row`].
pub fn keyed<V, K, T>(
    key: impl Into<SharedString>,
    items: impl IntoIterator<Item = (K, T)>,
    cx: &mut Context<V>,
) -> Vec<(K, T, Phase)>
where
    V: 'static,
    K: Clone + Eq + Hash + 'static,
    T: Clone + 'static,
{
    let slot = (cx.entity_id(), key.into());
    let now = cx.background_executor().now();
    let reduced = cx.reduce_motion();
    let items: Vec<(K, T)> = items.into_iter().collect();
    let (out, started_leaving) = LISTS.with(|lists| {
        let mut lists = lists.borrow_mut();
        let first = !lists.contains_key(&slot);
        let list = lists.entry(slot.clone()).or_insert_with(|| {
            Box::new(List::<K, T> {
                order: Vec::new(),
                items: HashMap::new(),
            })
        });
        let Some(list) = list.downcast_mut::<List<K, T>>() else {
            return (Vec::new(), false);
        };
        let keys: Vec<K> = items.iter().map(|(k, _)| k.clone()).collect();
        let mut values: HashMap<K, T> = items.into_iter().collect();
        let order = merged(&list.order, &keys);
        let mut out = Vec::with_capacity(order.len());
        let mut started_leaving = false;
        let mut kept = Vec::with_capacity(order.len());
        for k in order {
            let open = values.contains_key(&k);
            let before = list.items.remove(&k);
            started_leaving |= !open && before.as_ref().is_some_and(|(shown, _)| shown.open);
            let value = values.remove(&k).or_else(|| before.as_ref().map(|(_, v)| v.clone()));
            let (next, phase) = step(before.map(|(s, _)| s), open, now, reduced, MENU, !first, next_epoch);
            if let (Some(next), Some(phase), Some(value)) = (next, phase, value) {
                list.items.insert(k.clone(), (next, value.clone()));
                kept.push(k.clone());
                out.push((k, value, phase));
            }
        }
        list.order = kept;
        (out, started_leaving)
    });
    if started_leaving {
        notify_after(settle_time(MENU.exit), cx);
    }
    out
}

impl Phase {
    /// Shown, or on its way in.
    pub fn open(self) -> bool {
        !self.leaving
    }

    /// On its way out: draw it once more, and let it take no clicks.
    pub fn leaving(self) -> bool {
        self.leaving
    }

    /// An element that asks for the next frame while the progress moves. Put it in the tree of a thing drawn from
    /// this phase by hand; [`menu`](Self::menu) and [`row`](Self::row) include it.
    pub fn pump(self) -> impl IntoElement {
        let moving = self.moving;
        canvas(
            move |_, window, _| {
                if moving {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }

    /// Draw `menu` as this phase: it fades in while moving `travel` pixels (positive: up, as a menu over the composer
    /// rises from it; negative: down, as one under its trigger drops from it), and leaves the same way back. A leaving
    /// menu takes no clicks: a layer over it takes them.
    ///
    /// The wrapper is keyed `(id, epoch)`, the same while the menu is shown and while it leaves, so the menu keeps its
    /// element ids: its own state (a scroll offset, an animation inside it) carries on instead of starting over.
    pub fn menu(self, id: impl Into<SharedString>, travel: f32, menu: impl IntoElement) -> AnyElement {
        let t = self.progress;
        div()
            .id(ElementId::NamedInteger(id.into(), self.epoch as u64))
            .relative()
            .opacity(t)
            .top(px(travel * (1. - t)))
            .child(menu)
            .when(self.leaving, |frame| {
                frame.child(div().id("leaving").absolute().inset_0().occlude())
            })
            .child(self.pump())
            .into_any_element()
    }

    /// Draw a list row as this phase ([`keyed`]): its height folds between nothing and its own as it fades, so the
    /// rows around it glide instead of jumping. A leaving row takes no clicks.
    pub fn row(self, id: impl Into<ElementId>, row: impl IntoElement) -> AnyElement {
        let t = self.progress;
        let content = div()
            .relative()
            .opacity(t)
            .child(row)
            .when(self.leaving, |frame| {
                frame.child(div().id("leaving").absolute().inset_0().occlude())
            })
            .child(self.pump())
            .into_any_element();
        fold(id, t, content).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A numbering for one test, as the shared counter numbers openings.
    fn counter() -> impl FnMut() -> usize {
        let mut n = 0;
        move || {
            n += 1;
            n
        }
    }

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_closed_menu_that_never_opened_is_nothing() {
        let mut fresh = counter();
        assert_eq!(step(None, false, Instant::now(), false, MENU, true, &mut fresh).1, None);
    }

    #[test]
    fn opening_enters_closing_leaves_then_it_is_gone_and_forgotten() {
        let mut fresh = counter();
        let start = Instant::now();
        let (shown, phase) = step(None, true, start, false, MENU, true, &mut fresh);
        let phase = phase.unwrap();
        assert_eq!((phase.epoch, phase.progress, phase.open()), (1, 0., true));
        let (shown, phase) = step(shown, true, at(start, 500), false, MENU, true, &mut fresh);
        assert_eq!(phase.unwrap().progress, 1.);
        let (shown, phase) = step(shown, false, at(start, 500), false, MENU, true, &mut fresh);
        assert!(phase.unwrap().leaving());
        let (shown, phase) = step(shown, false, at(start, 550), false, MENU, true, &mut fresh);
        let mid = phase.unwrap().progress;
        assert!(mid > 0. && mid < 1., "{mid}");
        let (shown, phase) = step(shown, false, at(start, 1000), false, MENU, true, &mut fresh);
        assert!(
            shown.is_none() && phase.is_none(),
            "a menu that has left keeps no record"
        );
        let (_, phase) = step(shown, true, at(start, 1100), false, MENU, true, &mut fresh);
        assert_eq!(phase.unwrap().epoch, 2, "a new opening, under a new number");
    }

    #[test]
    fn closing_half_way_in_turns_around_from_where_it_is() {
        let mut fresh = counter();
        let start = Instant::now();
        let (shown, _) = step(None, true, start, false, MENU, true, &mut fresh);
        let (shown, phase) = step(shown, true, at(start, 60), false, MENU, true, &mut fresh);
        let half = phase.unwrap().progress;
        assert!(half > 0.2 && half < 0.9);
        let (shown, phase) = step(shown, false, at(start, 60), false, MENU, true, &mut fresh);
        assert_eq!(phase.unwrap().progress, half, "no jump to an end");
        // And opening again while it leaves keeps the same opening: its element ids hold.
        let (_, phase) = step(shown, true, at(start, 80), false, MENU, true, &mut fresh);
        let phase = phase.unwrap();
        assert_eq!(phase.epoch, 1);
        assert!(phase.progress > 0.1);
    }

    #[test]
    fn less_motion_opens_and_closes_at_once() {
        let mut fresh = counter();
        let start = Instant::now();
        let (shown, phase) = step(None, true, start, true, MENU, true, &mut fresh);
        assert_eq!(phase.unwrap().progress, 1.);
        assert_eq!(step(shown, false, start, true, MENU, true, &mut fresh).1, None);
    }

    #[test]
    fn a_removed_item_leaves_from_where_it_was() {
        assert_eq!(merged(&["a", "b", "c"], &["a", "c"]), ["a", "b", "c"]);
        assert_eq!(merged(&["a", "b", "c"], &["c"]), ["a", "b", "c"]);
        assert_eq!(merged(&["a", "b"], &["x", "b"]), ["a", "x", "b"]);
        assert_eq!(merged(&["a", "b", "c"], &["c", "a"]), ["c", "a", "b"]);
    }

    struct Rows {
        rows: Vec<&'static str>,
        seen: Vec<(&'static str, Phase)>,
    }

    impl Render for Rows {
        fn render(&mut self, _: &mut gpui_kit::Window, cx: &mut Context<Self>) -> impl IntoElement {
            let rows = self.rows.iter().map(|r| (*r, *r)).collect::<Vec<_>>();
            self.seen = keyed("rows", rows, cx).into_iter().map(|(k, _, p)| (k, p)).collect();
            div()
        }
    }

    #[gpui_kit::test]
    fn a_list_sits_still_first_then_rows_enter_and_leave(cx: &mut gpui_kit::TestAppContext) {
        let (rows, cx) = cx.add_window_view(|_, _| Rows {
            rows: vec!["a", "b"],
            seen: Vec::new(),
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        rows.read_with(cx, |rows, _| {
            assert!(rows.seen.iter().all(|(_, p)| p.progress == 1. && p.open()));
        });
        rows.update(cx, |rows, cx| {
            rows.rows = vec!["a", "c"];
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        rows.read_with(cx, |rows, _| {
            let seen: Vec<_> = rows.seen.iter().map(|(k, p)| (*k, p.leaving(), p.progress)).collect();
            assert_eq!(seen, [("a", false, 1.), ("b", true, 1.), ("c", false, 0.)]);
        });
        cx.executor().advance_clock(Duration::from_secs(1));
        rows.update(cx, |_, cx| cx.notify());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        rows.read_with(cx, |rows, _| {
            let seen: Vec<_> = rows.seen.iter().map(|(k, p)| (*k, p.progress)).collect();
            assert_eq!(seen, [("a", 1.), ("c", 1.)]);
        });
    }
}
