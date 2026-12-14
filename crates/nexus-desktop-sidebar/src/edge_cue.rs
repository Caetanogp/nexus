//! The sidebar edge cue: its rules (which waiting sessions the list's view does not show, which is nearest, where the
//! cue sits and how far the list scrolls to show a session) and its view ([`EdgeCue`]), which reads the list's marks
//! after prepaint and draws the cue. The app's `workspace/sidebar_edge_cue.rs` works out the cue from the window's
//! sessions and goes to one, for the host (`host.rs`).

use gpui_kit::*;

use crate::rows::ROW;
use crate::session_drop::Place;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use nexus_desktop_composer::status_marks::Marks;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::glass::FloatingGround;
use nexus_desktop_ui::i18n::tr;
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;

use crate::host::SidebarHost;
use crate::rows::ROW_TEXT;

/// The cue's inset from the list's sides and from the edge it sits on.
pub const INSET: f32 = 8.;
/// The edge of the list the cue sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
}

/// Where a waiting session is in the window, top to bottom: its row's mark, or its folded project's head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub top: f32,
    pub bottom: f32,
    pub folded: bool,
}

impl Spot {
    pub fn of(bounds: Bounds<Pixels>, folded: bool) -> Self {
        Spot {
            top: bounds.top().into(),
            bottom: bounds.bottom().into(),
            folded,
        }
    }

    pub fn middle(self) -> f32 {
        (self.top + self.bottom) / 2.
    }
}

/// The waiting sessions out of sight: how many, the nearest one's index, and the edge it lies beyond.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Out {
    pub nearest: usize,
    pub edge: Edge,
    pub count: usize,
}

/// Which waiting sessions the list's view (`top` to `bottom`) does not show, and which is nearest. A row is in view
/// when its mark's middle is. A session in a folded project is out of view wherever its head is: it lies beyond the
/// edge its head lies beyond, and below when its head is in view. Nearest is the least distance from the view; the
/// first in list order wins a tie.
pub fn out_of_view(spots: &[Spot], top: f32, bottom: f32) -> Option<Out> {
    let mut count = 0;
    let mut nearest: Option<(f32, usize, Edge)> = None;
    for (ix, spot) in spots.iter().enumerate() {
        let middle = spot.middle();
        let (distance, edge) = if middle < top {
            (top - middle, Edge::Top)
        } else if middle > bottom {
            (middle - bottom, Edge::Bottom)
        } else if spot.folded {
            (0., Edge::Bottom)
        } else {
            continue;
        };
        count += 1;
        if nearest.is_none_or(|(best, _, _)| distance < best) {
            nearest = Some((distance, ix, edge));
        }
    }
    nearest.map(|(_, nearest, edge)| Out { nearest, edge, count })
}

/// The list's scroll offset (`offset`, 0 down to `-max`) that brings a session's row (`spot`) to the middle of the
/// view (`top` to `bottom`), or as near as the list scrolls.
pub fn offset_to_show(offset: f32, max: f32, spot: Spot, top: f32, bottom: f32) -> f32 {
    (offset + (top + bottom) / 2. - spot.middle()).clamp(-max.max(0.), 0.)
}

/// The cue's box in its view, whose origin is `frame`'s: a row inset from the list's sides, on the list's `edge`.
pub fn place(edge: Edge, list: Bounds<Pixels>, frame: Bounds<Pixels>) -> Bounds<Pixels> {
    let left = list.left() - frame.left() + px(INSET);
    let width = (list.size.width - px(INSET * 2.)).max(px(0.));
    let top = match edge {
        Edge::Top => list.top() - frame.top() + px(INSET),
        Edge::Bottom => list.bottom() - frame.top() - px(INSET + ROW),
    };
    Bounds::new(point(left, top), size(width, px(ROW)))
}

/// A waiting session the cue can point to.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub session: String,
    pub title: SharedString,
    pub project: SharedString,
    /// The folded project or section it is hidden in, to unfold.
    pub folded: Option<Place>,
    pub spot: Spot,
}

/// What the cue shows: the nearest waiting session out of sight, how many are, and where the cue goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub edge: Edge,
    pub count: usize,
    pub target: Target,
    pub place: Bounds<Pixels>,
}

/// What the list showed at its last prepaint, as far as the cue reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub marks: Vec<(SharedString, Bounds<Pixels>)>,
    pub list: Bounds<Pixels>,
    pub frame: Bounds<Pixels>,
    pub filtering: bool,
}

// The cue's view.

/// How far the cue rises as it comes in.
const RISE: f32 = 4.;
/// The still dot before "Needs you".
const DOT: f32 = 6.;
/// The mark id a folded project's head gives its state (the app's `sidebar.rs`, `render_projects`).
pub const PROJECT_MARK: &str = "project-";
/// The mark id a folded section's head gives its state (`sidebar_sections.rs`, `render_section_head`).
pub const SECTION_MARK: &str = "section-";
/// How long a folded project may take to unfold before its session opens anyway.
const UNFOLD_WAIT: Duration = Duration::from_millis(600);

/// The cue's view, drawn over the sidebar's pane after its moving marks (the app's `sidebar.rs`, `render_sidebar`).
pub struct EdgeCue {
    /// The window, which knows the sessions behind the marks and goes to them (`host.rs`).
    host: Rc<dyn SidebarHost>,
    marks: Marks,
    list: ScrollHandle,
    /// The last snapshot the probe took, so a frame that changes nothing asks for no update.
    seen: Rc<RefCell<Option<Snapshot>>>,
    shown: Option<Cue>,
    /// The cue shown last, drawn while it leaves.
    last: Option<Cue>,
    /// A session in a folded project the person went to: it opens once its row is in the list.
    unfolding: Option<Target>,
    /// Opens `unfolding` if its row never shows.
    _unfold_wait: Task<()>,
}

impl EdgeCue {
    /// `marks` are the sidebar list's, and `list` its scroll.
    pub fn new(host: Rc<dyn SidebarHost>, marks: &Marks, list: &ScrollHandle, cx: &mut App) -> Entity<Self> {
        let (marks, list) = (marks.clone(), list.clone());
        cx.new(|_| EdgeCue {
            host,
            marks,
            list,
            seen: Rc::default(),
            shown: None,
            last: None,
            unfolding: None,
            _unfold_wait: Task::ready(()),
        })
    }

    /// What the cue shows now; None while hidden.
    #[cfg(any(test, feature = "test-support"))]
    pub fn shown(&self) -> Option<&Cue> {
        self.shown.as_ref()
    }

    /// The list drew its waiting marks somewhere else: work out the cue again.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.seen.borrow().clone() else {
            return;
        };
        let host = self.host.clone();
        // An unfolded project's session opens once its row is in the list, brought into view.
        if let Some(target) = self.unfolding.clone()
            && let Some((_, bounds)) = snapshot.marks.iter().find(|(id, _)| id.as_ref() == target.session)
        {
            let target = Target {
                spot: Spot::of(*bounds, false),
                folded: None,
                ..target
            };
            self.unfolding = None;
            self._unfold_wait = Task::ready(());
            let list = self.list.clone();
            host.go_to_waiting(&target, &list, window, cx);
            return;
        }
        let next = if self.unfolding.is_some() {
            None
        } else {
            host.edge_cue(&snapshot, cx)
        };
        if next != self.shown {
            if next.is_some() {
                self.last = next.clone();
            }
            self.shown = next;
            cx.notify();
        }
    }

    /// The person pressed the cue: go to the session it names.
    fn go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cue) = self.shown.clone() else {
            return;
        };
        let host = self.host.clone();
        let target = cue.target;
        let Some(folded) = target.folded.clone() else {
            let list = self.list.clone();
            host.go_to_waiting(&target, &list, window, cx);
            return;
        };
        // Its row shows once the project or section has unfolded: it opens then (`refresh`), or after a while if it
        // never shows.
        host.unfold(&folded, cx);
        self.unfolding = Some(target);
        self.shown = None;
        self._unfold_wait = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(UNFOLD_WAIT).await;
            let opened = this.update_in(cx, |cue, window, cx| {
                let Some(target) = cue.unfolding.take() else {
                    return;
                };
                let list = cue.list.clone();
                cue.host.clone().go_to_waiting(&target, &list, window, cx);
            });
            if let Err(error) = opened {
                eprintln!("nexus-desktop-gpui: the waiting session did not open: {error:#}");
            }
        });
        cx.notify();
    }

    /// Reads where the list put its waiting marks, after the list's prepaint, and asks for an update when that changed.
    fn probe(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (marks, list, seen) = (self.marks.clone(), self.list.clone(), self.seen.clone());
        let (host, cue) = (self.host.clone(), cx.entity().downgrade());
        canvas(
            move |frame, window, cx| {
                let filtering = host.filtering(cx);
                let snapshot = Snapshot {
                    marks: marks.waiting(),
                    list: list.bounds(),
                    frame,
                    filtering,
                };
                if seen.borrow().as_ref() == Some(&snapshot) {
                    return;
                }
                *seen.borrow_mut() = Some(snapshot);
                window.defer(cx, move |window, cx| {
                    if let Err(error) = cue.update(cx, |cue, cx| cue.refresh(window, cx)) {
                        eprintln!("nexus-desktop-gpui: the sidebar's edge cue was not updated: {error:#}");
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// The cue's row as `phase` draws it: it rises as it comes in, and fades as it leaves.
    fn draw(&self, phase: motion::Phase, cue: Cue, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let text: SharedString = if cue.count > 1 {
            tr("{count} need you").replace("{count}", &cue.count.to_string()).into()
        } else {
            tr("Needs you")
        };
        let tip: SharedString = tr("In {project}").replace("{project}", &cue.target.project).into();
        let arrow = match cue.edge {
            Edge::Top => Lucide::ArrowUp,
            Edge::Bottom => Lucide::ArrowDown,
        };
        let row = h_flex()
            .id("sidebar-edge-cue")
            .debug_selector(|| "sidebar-edge-cue".into())
            .size_full()
            .px(px(10.))
            .gap(px(8.))
            .rounded(px(8.))
            .floating_ground(8.0, palette.pop, false, &palette)
            .shadow(palette.pop_shadow(palette.pop_ring()))
            .text_size(px(ROW_TEXT))
            .cursor_pointer()
            .occlude()
            // Still: a wait on the person never moves (render rule 6).
            .child(div().size(px(DOT)).flex_none().rounded_full().bg(palette.waiting()))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.foreground)
                    .child(text),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_color(palette.muted)
                    .when(cue.count == 1, |title| title.child(cue.target.title.clone())),
            )
            .child(glyph(arrow, palette.icon).size(px(14.)))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .when(phase.open(), |row| {
                row.on_click(cx.listener(|cue, _, window, cx| cue.go(window, cx)))
            });
        let (epoch, leaving) = match phase {
            motion::Phase::Open { epoch } => (epoch, None),
            motion::Phase::Leaving { since, epoch } => (epoch, Some(since)),
        };
        let fade = leaving.map_or(0., |since| {
            motion::ease_out((since.elapsed().as_secs_f32() / motion::UI_EXIT.as_secs_f32()).clamp(0., 1.))
        });
        let place = cue.place;
        div()
            .absolute()
            .left(place.left())
            .top(place.top())
            .w(place.size.width)
            .h(place.size.height)
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(row)
                    .when_some(leaving, |frame, since| {
                        // The entrance has ended and asks for no frames: this asks for them while the cue leaves.
                        frame.child(div().absolute().size_0().with_animation(
                            SharedString::from(format!("sidebar-edge-cue-out-{since:?}")),
                            Animation::new(motion::UI_EXIT),
                            |pump, _| pump,
                        ))
                    })
                    .with_animation(
                        ("sidebar-edge-cue", epoch),
                        Animation::new(motion::UI).with_easing(motion::ease_out),
                        move |frame, t| {
                            frame
                                .opacity(t * (1. - fade))
                                .top(px(RISE * (1. - t) + RISE * 0.5 * fade))
                        },
                    ),
            )
            .into_any_element()
    }
}

impl Render for EdgeCue {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = motion::presence_for("sidebar-edge-cue", self.shown.is_some(), motion::UI_EXIT, cx);
        let theme = self.host.theme(cx);
        let cue = phase
            .zip(self.shown.clone().or_else(|| self.last.clone()))
            .zip(theme)
            .map(|((phase, cue), theme)| {
                let palette = Palette::for_choice(theme, window.appearance());
                self.draw(phase, cue, palette, cx)
            });
        div().absolute().inset_0().child(self.probe(cx)).children(cue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn row(top: f32) -> Spot {
        Spot {
            top,
            bottom: top + 14.,
            folded: false,
        }
    }

    fn folded(top: f32) -> Spot {
        Spot {
            folded: true,
            ..row(top)
        }
    }

    #[test]
    fn no_cue_while_every_waiting_row_is_in_view() {
        assert_eq!(out_of_view(&[], 100., 500.), None);
        assert_eq!(out_of_view(&[row(120.), row(480.)], 100., 500.), None);
    }

    #[test]
    fn a_row_below_the_view_puts_the_cue_on_the_bottom_edge_and_one_above_on_the_top() {
        assert_eq!(
            out_of_view(&[row(120.), row(700.)], 100., 500.),
            Some(Out {
                nearest: 1,
                edge: Edge::Bottom,
                count: 1
            })
        );
        assert_eq!(
            out_of_view(&[row(20.), row(300.)], 100., 500.),
            Some(Out {
                nearest: 0,
                edge: Edge::Top,
                count: 1
            })
        );
    }

    #[test]
    fn the_nearest_of_several_out_of_sight_leads_and_all_are_counted() {
        let out = out_of_view(&[row(-400.), row(900.), row(540.), row(60.)], 100., 500.);
        assert_eq!(
            out,
            Some(Out {
                nearest: 3,
                edge: Edge::Top,
                count: 4
            })
        );
    }

    #[test]
    fn a_row_half_cut_by_the_edge_is_in_view_when_its_middle_is() {
        // Its mark runs from 490 to 504: the middle, 497, is in view.
        assert_eq!(out_of_view(&[row(490.)], 100., 500.), None);
        assert!(out_of_view(&[row(494.)], 100., 500.).is_some());
    }

    #[test]
    fn a_session_in_a_folded_project_is_out_of_sight_even_under_a_head_in_view() {
        assert_eq!(
            out_of_view(&[folded(200.)], 100., 500.),
            Some(Out {
                nearest: 0,
                edge: Edge::Bottom,
                count: 1
            })
        );
        // Its head in view is nearer than a row below the view.
        assert_eq!(
            out_of_view(&[row(600.), folded(200.)], 100., 500.).map(|out| (out.nearest, out.count)),
            Some((1, 2))
        );
        // A folded project above the view points up.
        assert_eq!(
            out_of_view(&[folded(10.)], 100., 500.).map(|out| out.edge),
            Some(Edge::Top)
        );
    }

    #[test]
    fn going_to_a_row_brings_it_to_the_middle_of_the_view_as_far_as_the_list_scrolls() {
        // The row's middle is at 707; the view's middle at 300.
        assert_eq!(offset_to_show(0., 1000., row(700.), 100., 500.), -407.);
        assert_eq!(
            offset_to_show(-200., 1000., row(20.), 100., 500.),
            0.,
            "not past the top"
        );
        assert_eq!(
            offset_to_show(0., 150., row(700.), 100., 500.),
            -150.,
            "not past the end"
        );
    }

    #[test]
    fn the_cue_sits_inside_the_list_on_its_edge() {
        let frame = Bounds::new(point(px(8.), px(40.)), size(px(260.), px(800.)));
        let list = Bounds::new(point(px(8.), px(240.)), size(px(260.), px(500.)));
        assert_eq!(
            place(Edge::Bottom, list, frame),
            Bounds::new(point(px(8.), px(700. - 8. - ROW)), size(px(244.), px(ROW)))
        );
        assert_eq!(
            place(Edge::Top, list, frame),
            Bounds::new(point(px(8.), px(208.)), size(px(244.), px(ROW)))
        );
    }
}
