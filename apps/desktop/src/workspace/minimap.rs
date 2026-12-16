//! The scroll minimap of a long chat or Code session, as the Nexus app's (`ui/.../nexus-ui/chat/minimap.tsx`): a thin rail
//! at the area's right edge, one 6px dot per message you sent, brighter while
//! on screen, under a pill that spans what is on screen. Answers keep their place on the rail without a dot. Hovering the rail previews the nearest message's
//! first line, and a click jumps to it. A press and drag takes the chat along: the list follows the message under the
//! pointer until the button is released. The wheel over the rail scrolls the chat. A Code session's rows are its messages
//! and its answers, each answer a turn of several items (`code_view.rs`'s `minimap_rows`).
//!
//! A conversation longer than the rail holds at [`PITCH`] gets a window instead: the stops around what is on screen,
//! with how many rows lie past each end, and a thin bar beside them for where the screen sits among the loaded rows.
//! A drag holds the window still, so the stops do not move under the pointer, and slides it while held past an end.
//! The window is held as a count from the end: an older page landing above leaves it where it was.
//!
//! The Nexus app puts a tick where its message starts, in proportion to the thread's height. GPUI's list measures only
//! the messages near the screen and keeps their offsets to itself, so here the ticks are spaced evenly, one place per
//! message. The rail reads the list as it was last laid out; a canvas after the list asks for one more frame when that
//! changed, so the rail never lags a frame behind a scroll or a resize.
//!
//! The rules (the rail's place, the ticks, the window and its slide, the preview's first line) are
//! `nexus_desktop_ui::minimap`'s; this file draws the rail and answers its pointer.

use crate::workspace::glass::FloatingGround;
use gpui_kit::prelude::*;
use gpui_kit::*;

use std::cell::Cell;
use std::rc::Rc;

use super::Workspace;
use super::transcript::Entry;
use crate::model::Role;
use crate::palette::Palette;
pub(super) use nexus_desktop_ui::minimap::*;

/// Where the workspace keeps a list's [`MinimapState`]; None once that list is gone.
pub(super) type Slot = fn(&mut Workspace) -> Option<&mut MinimapState>;

/// A list's minimap: the list, its rows in order, and its state.
pub(super) struct Minimap<'a> {
    pub id: &'static str,
    pub list: ListState,
    pub rows: Vec<Row>,
    /// The item after the last row's: the tail (the loading lines, the working line), which no tick stands for.
    pub end: usize,
    /// The centered column's width with its gutters (`Workspace::column_width`).
    pub column: f32,
    pub state: &'a MinimapState,
    pub slot: Slot,
}

impl Workspace {
    /// The rail beside the open chat: one row per message.
    pub(super) fn render_chat_minimap(
        &self,
        entries: &[Entry],
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = entries
            .iter()
            .enumerate()
            .map(|(item, entry)| Row {
                item,
                user: entry.role == Role::User,
            })
            .collect();
        let map = Minimap {
            id: "chat-minimap",
            list: self.chat_list.list.clone(),
            rows,
            end: entries.len(),
            column: self.column_width(),
            state: &self.chat_list.minimap,
            slot: chat_minimap,
        };
        self.render_minimap(
            map,
            &|row| {
                let entry = &entries[row];
                let text = match entry.role {
                    Role::User => first_line(&entry.text, PREVIEW),
                    Role::Assistant => first_line(&entry.streamed, PREVIEW),
                };
                let text = if !text.is_empty() {
                    text
                } else if !entry.attachments.is_empty() {
                    "Attachment".into()
                } else {
                    "No text".into()
                };
                (if entry.role == Role::User { "You" } else { "Answer" }, text)
            },
            palette,
            cx,
        )
    }

    /// A list's rail (see the module's comment), and the canvas that keeps it in step with the list. `preview` gives
    /// a row's label and first line, for the tick under the pointer.
    pub(super) fn render_minimap(
        &self,
        map: Minimap<'_>,
        preview: &dyn Fn(usize) -> (&'static str, String),
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items: Vec<usize> = map.rows.iter().map(|row| row.item).collect();
        let (end, column) = (map.end, map.column);
        let drawn = rail(&map.list, &items, end, column);
        // A drag whose rail is not drawn (the area narrowed under it) has no listener of its own, and its release goes
        // unseen: this canvas, drawn every frame, ends it at the first move without the button.
        let orphan = (drawn.is_none() && map.state.drag.is_some()).then(|| (cx.entity().downgrade(), map.slot));
        let watch = {
            let list = map.list.clone();
            canvas(
                move |_, window, _| {
                    // The list laid out after this was rendered: draw again if the rail would move.
                    if rail(&list, &items, end, column) != drawn {
                        window.refresh();
                    }
                },
                move |_, _, window, _| {
                    let Some((workspace, slot)) = orphan else {
                        return;
                    };
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && event.pressed_button != Some(MouseButton::Left) {
                            end_drag(&workspace, slot, cx);
                        }
                    });
                },
            )
            .absolute()
            .size_0()
        };
        let element = drawn.map(|rail| render_rail(map, rail, preview, palette, cx));
        // Pinned to the area's corner: with no inset, it would sit after the list, below the area's foot.
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_0()
            .child(watch)
            .children(element)
            .into_any_element()
    }
}

impl Workspace {
    /// Slides the dragged window of the list at `slot` while the pointer is held past an end, one timer a drag. It
    /// stops when the drag ends, comes back over the rail, or reaches the last window. At the first window it keeps
    /// asking for frames: the rail's paint scrolls to the top stop, and the Code view reads an older page when its
    /// list nears the top (`code_view.rs`, `OLDER_MARGIN`).
    fn slide_minimap(&mut self, slot: Slot, cx: &mut Context<Self>) {
        let Some(drag) = slot(self).and_then(|state| state.drag.as_mut()) else {
            return;
        };
        if drag.slide.is_some() {
            return;
        }
        drag.slide = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SLIDE_EVERY).await;
                let going = this
                    .update(cx, |this, cx| {
                        let Some(state) = slot(this) else {
                            return false;
                        };
                        let Some(drag) = state.drag.as_mut() else {
                            return false;
                        };
                        if !drag.drawn.replace(false) {
                            state.drag = None;
                            state.hover = None;
                            cx.notify();
                            return false;
                        }
                        let next = slide(drag.from_end, drag.rows.get(), drag.size.get(), drag.over);
                        if drag.over == 0. || (drag.over > 0. && next == drag.from_end) {
                            // Dropping its own task: it stops at this await's end.
                            drag.slide = None;
                            return false;
                        }
                        drag.from_end = next;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !going {
                    break;
                }
            }
        }));
    }
}

/// Ends the drag of the list at `slot` without a jump, its preview with it.
fn end_drag(workspace: &WeakEntity<Workspace>, slot: Slot, cx: &mut App) {
    let _ = workspace.update(cx, |this, cx| {
        if let Some(state) = slot(this)
            && state.drag.take().is_some()
        {
            state.hover = None;
            cx.notify();
        }
    });
}

/// The open chat's minimap state.
fn chat_minimap(this: &mut Workspace) -> Option<&mut MinimapState> {
    Some(&mut this.chat_list.minimap)
}

fn render_rail(
    map: Minimap<'_>,
    rail: Rail,
    preview: &dyn Fn(usize) -> (&'static str, String),
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let Minimap {
        id,
        list,
        rows,
        state,
        slot,
        ..
    } = map;
    let users: Vec<bool> = rows.iter().map(|row| row.user).collect();
    let count = users.len();
    let size = window_size(rail.height);
    let windowed = count > size;
    let drag = state.drag.as_ref();
    if let Some(drag) = drag {
        drag.rows.set(count);
        drag.size.set(size);
        drag.drawn.set(true);
    }
    let start = match drag {
        Some(drag) if windowed => drag.start(count, size),
        _ if windowed => window_start(count, size, rail.shown),
        _ => 0,
    };
    let ticks = if windowed {
        window_ticks(&users, start, size)
    } else {
        layout_ticks(&users, rail.height)
    };
    let bottom = ticks.last().map_or(0., |tick| tick.y);
    let last = ticks.len().saturating_sub(1);
    let dragging = drag.is_some();
    let held_over = drag.map_or(0., |drag| drag.over);
    let hover = state.hover.filter(|&at| at < ticks.len());
    let tip = hover.map(|at| {
        let (who, text) = preview(tick_target(&ticks[at], &users));
        (ticks[at].y, who, text)
    });

    let pointer = {
        let ticks = ticks.clone();
        move |position: Point<Pixels>| nearest_tick(&ticks, f32::from(position.y) - rail.window_top)
    };
    // Past a windowed rail's end; zero for one that shows every row, which has nothing to slide to.
    let past = move |position: Point<Pixels>| {
        if windowed {
            overshoot(f32::from(position.y) - rail.window_top, bottom)
        } else {
            0.
        }
    };
    // Scrolls the list to the message tick `at` stands for.
    let go = {
        let list = list.clone();
        let ticks = ticks.clone();
        let users = users.clone();
        let items: Vec<usize> = rows.iter().map(|row| row.item).collect();
        Rc::new(move |at: usize| {
            if let Some(tick) = ticks.get(at) {
                list.scroll_to(ListOffset {
                    item_ix: items[tick_target(tick, &users)],
                    offset_in_item: px(0.),
                });
            }
        })
    };
    // While the left button drags this rail, the window's moves and its release are the rail's, wherever the pointer
    // goes: a drag that slides off the narrow rail keeps scrolling, and a release anywhere ends it. Capture runs them
    // before any element's own listener. Held past a windowed rail's end, each frame scrolls to the stop at that end
    // as the timer slides the window.
    let follow = dragging.then(|| {
        let workspace = cx.entity().downgrade();
        let (pointer, go) = (pointer.clone(), go.clone());
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                if held_over != 0. {
                    go(if held_over < 0. { 0 } else { last });
                }
                let (moving, at_move, go_move) = (workspace.clone(), pointer.clone(), go.clone());
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let held = event.pressed_button == Some(MouseButton::Left);
                    let over = past(event.position);
                    let at = if over < 0. {
                        Some(0)
                    } else if over > 0. {
                        Some(last)
                    } else {
                        at_move(event.position)
                    };
                    let _ = moving.update(cx, |this, cx| {
                        let Some(state) = slot(this) else {
                            return;
                        };
                        let Some(drag) = state.drag.as_mut() else {
                            return;
                        };
                        if !held {
                            // The release went elsewhere: the drag is over, where it got to.
                            state.drag = None;
                            state.hover = None;
                            cx.notify();
                            return;
                        }
                        drag.over = over;
                        // Every move scrolls, not only a move to another tick: the stop under a still pointer can
                        // stand for another message once an older page lands.
                        state.hover = at;
                        if let Some(at) = at {
                            go_move(at);
                        }
                        if over != 0. {
                            this.slide_minimap(slot, cx);
                        }
                        cx.notify();
                    });
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    let (at, on_rail) = (pointer(event.position), rail.contains(event.position));
                    let _ = workspace.update(cx, |this, cx| {
                        if let Some(state) = slot(this)
                            && release(state, at, on_rail, &*go)
                        {
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .size_0()
    });
    let (hover_at, press_at, tap_at, tap_go) = (pointer.clone(), pointer.clone(), pointer, go);

    div()
        .id(id)
        .absolute()
        .left(px(rail.left))
        .top(px(rail.top))
        .w(px(RAIL))
        .h(px(rail.height))
        .cursor_pointer()
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            let at = hover_at(event.position);
            if let Some(state) = slot(this)
                && state.drag.is_none()
                && state.hover != at
            {
                state.hover = at;
                cx.notify();
            }
        }))
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            // A drag keeps its preview off the rail: the release clears it.
            if !hovered
                && let Some(state) = slot(this)
                && state.drag.is_none()
                && state.hover.take().is_some()
            {
                cx.notify();
            }
        }))
        .on_scroll(cx.listener(move |_, event: &ScrollEvent, window, cx| {
            let delta = event.delta.pixel_delta(window.line_height());
            if delta.y > px(0.) {
                list.pause_following_tail();
            }
            list.scroll_by(-delta.y);
            cx.notify();
        }))
        // The press starts the gesture; the release jumps (`release`). Stopping it keeps GPUI Kit's window selection
        // from starting a text selection under the rail, and `prevent_default` keeps the focus where it is (the
        // composer keeps the keyboard). The Code view's capture-phase cite listener still sees it.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                if let Some(state) = slot(this) {
                    state.drag = Some(Drag {
                        from_end: count - start,
                        rows: Cell::new(count),
                        size: Cell::new(size),
                        drawn: Cell::new(true),
                        over: 0.,
                        slide: None,
                    });
                    state.hover = press_at(event.position);
                }
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }),
        )
        // A tap can release before the frame that adds `follow`: the rail ends that drag. Only a drag this list
        // started: a text selection released over the rail is not a click on it.
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseUpEvent, _, cx| {
                if let Some(state) = slot(this)
                    && release(state, tap_at(event.position), true, &*tap_go)
                {
                    cx.notify();
                }
            }),
        )
        .children(follow)
        // A windowed rail: how many rows lie past each end, and where the screen sits among the loaded rows.
        .when(windowed && start > 0, |rail| {
            rail.child(end_count(format!("↑ {start}"), -20., palette))
        })
        .when(windowed && start + ticks.len() < count, |rail| {
            rail.child(end_count(
                format!("↓ {}", count - start - ticks.len()),
                bottom + 8.,
                palette,
            ))
        })
        .children(windowed.then(|| position_bar(rail.span, count, bottom, palette)))
        // What is on screen, as a pill behind its dots. It follows the scroll continuously (`minimap_span.rs`), as a
        // web page's scrollbar does, instead of stepping a message at a time.
        .children(rail.span.map(|span| {
            let (top, height) = nexus_desktop_ui::minimap_span::pill(&ticks, span, rail.height);
            div()
                .debug_selector(|| "minimap-pill".into())
                .absolute()
                .right_0()
                .top(px(top))
                .w(px(TRACK))
                .h(px(height))
                .rounded_full()
                .bg(palette.hover)
        }))
        // One 6 dot per message you sent: brighter on screen, the strongest ink under the pointer.
        .children(ticks.iter().enumerate().filter(|(_, tick)| tick.user).map(|(i, tick)| {
            let color = if hover == Some(i) {
                palette.strong
            } else if tick_shown(tick, rail.shown) {
                palette.muted
            } else {
                palette.faint.opacity(0.45)
            };
            div()
                .absolute()
                .right(px(3.))
                .top(px(tick.y - 3.))
                .size(px(6.))
                .rounded_full()
                .bg(color)
        }))
        // An answer under the pointer has no dot: a ring marks the stop the preview and a click stand for.
        .children(hover.filter(|&at| !ticks[at].user).map(|at| {
            div()
                .absolute()
                .right(px(3.))
                .top(px(ticks[at].y - 3.))
                .size(px(6.))
                .rounded_full()
                .border_1()
                .border_color(palette.strong)
        }))
        .when_some(tip, |rail, (y, who, text)| {
            // The first line of the row under the pointer, left of the rail, centred on its tick.
            // Deferred, so it paints over the panes and the dock beside the chat instead of under them.
            rail.child(
                deferred(
                    h_flex_tip()
                        .absolute()
                        .right(px(RAIL + 12.))
                        .top(px(y - 15.))
                        .h(px(30.))
                        .max_w(px(320.))
                        .px(px(10.))
                        .rounded(px(12.))
                        .floating_ground(12.0, palette.menu, false, &palette)
                        .shadow(palette.pop_shadow(palette.pop_ring()))
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(palette.faint)
                                .child(who),
                        )
                        .child(
                            div()
                                .min_w(px(0.))
                                .truncate()
                                .text_color(palette.foreground)
                                .child(text),
                        ),
                )
                .with_priority(1),
            )
        })
        .into_any_element()
}

/// A windowed rail's bar beside the stops, `span` px tall: where the screen sits among all `count` rows, as the
/// fractional rows of [`Rail::span`], so it slides with the scroll.
fn position_bar(screen: Option<(f32, f32)>, count: usize, span: f32, palette: Palette) -> Div {
    let rows = count.max(1) as f32;
    let (first, last) = screen.unwrap_or((rows, rows));
    let span = span.max(1.);
    let top = (first / rows * span).min(span - 4.);
    let height = (last / rows * span - top).max(4.);
    div()
        .absolute()
        .right(px(TRACK + 3.))
        .top_0()
        .w(px(2.))
        .h(px(span))
        .rounded_full()
        .bg(palette.faint.opacity(0.25))
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(top))
                .w(px(2.))
                .h(px(height))
                .rounded_full()
                .bg(palette.muted),
        )
}

/// A windowed rail's count of the rows past one end, right-aligned over the track at `top`.
fn end_count(text: String, top: f32, palette: Palette) -> Div {
    div()
        .absolute()
        .right_0()
        .top(px(top))
        .text_size(px(10.))
        .line_height(px(12.))
        .whitespace_nowrap()
        .text_color(palette.faint)
        .child(text)
}

/// The preview's row: its parts on one baseline, 8px apart, never wrapped.
fn h_flex_tip() -> Div {
    div().flex().flex_row().items_center().gap(px(8.)).whitespace_nowrap()
}
