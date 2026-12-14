//! Dragging a session in the sidebar. A session row lifts into a raised copy under the pointer,
//! and its place in the list dims. Over a row of its project, a line shows where it lands; over a group or its own
//! project, the group lights up. An empty "Settled" or "Snoozed" opens as a target only while a drag could land in
//! it. The row then lands with a fill that fades.
//!
//! The drag is a state machine (`session_drag_machine.rs`), and what a drop does is a plain rule (`session_drop.rs`).
//! This file draws them, tells the machine what the pointer does, and applies what lands with what the menus call.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::folder_motion::Transition;
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;

use crate::rows::{ROW, ROW_TEXT};
pub use crate::session_drag_machine::{Event, Phase, Step};
pub use crate::session_drop::{Facts, Place, Plan, Put, Spot, Target};
use crate::view::{Sidebar, SidebarEvent};

/// How long a dropped row's fill takes to fade: long enough to find the row in its new place.
pub const LAND: Duration = Duration::from_millis(600);
/// How far the dragged row's place dims: still there, so the list does not jump while the drag goes on.
pub const LIFTED: f32 = 0.4;

/// The session being dragged, and the raised copy drawn under the pointer.
#[derive(Clone)]
pub struct SessionDrag {
    pub facts: Facts,
    pub title: SharedString,
    /// How many sessions the drag carries: the dragged one and the picked ones with it.
    pub count: usize,
    pub palette: Palette,
}

/// Where a project's or a section's row sits, for a session dropped on it.
pub struct RowSlot {
    /// The list's order key (a project's lead's id, or a section's key), and the project's Code projects (one per copy
    /// of the repository; none for a section).
    pub project: String,
    /// The section the row is in, if it is in one (`session_drop::Spot::section`).
    pub section: Option<String>,
    pub members: Rc<[String]>,
    /// The project's sessions in their order on screen.
    pub listed: Rc<[String]>,
    /// The row's family (`session_tree::families`): its top-level session, and its last row.
    pub top: String,
    pub last: String,
    /// Whether the family's top session is pinned.
    pub pinned: bool,
}

impl RowSlot {
    /// The spot a session lands at with the pointer on row `id`: before the family in its top row's upper half, after
    /// the family anywhere else.
    pub fn spot(&self, id: &str, lower: bool) -> Spot {
        Spot {
            project: self.project.clone(),
            section: self.section.clone(),
            members: self.members.clone(),
            listed: self.listed.clone(),
            id: self.top.clone(),
            after: id != self.top || lower,
            pinned: self.pinned,
        }
    }

    /// Where row `id` draws the line for `spot`: over its top edge (false), under its bottom one (true), or not at all.
    pub fn line(&self, id: &str, spot: &Spot) -> Option<bool> {
        if spot.id != self.top || spot.project != self.project {
            return None;
        }
        match spot.after {
            false => (id == self.top).then_some(false),
            true => (id == self.last).then_some(true),
        }
    }
}

/// The sidebar's drag: the machine, the lifted row's dimming, the lit targets and the row that landed last.
#[derive(Default)]
pub struct DragState {
    phase: Phase,
    lift: Transition,
    lit: HashMap<Place, Transition>,
    landed: Option<(String, Transition)>,
    /// Opens a folded group the drag rests over, once `session_drag_edge::SPRING` passes.
    pub spring: Option<Task<()>>,
    /// Scrolls the list while the pointer rests near its edge, at `scroll_speed` pixels a frame.
    pub scroll: Option<Task<()>>,
    pub scroll_speed: f32,
    /// The snooze presets shown under "Snoozed" as targets, with their times, read once when the drag rested over it:
    /// a time read on each frame would make a new target on each frame.
    pub presets: Option<Vec<(&'static str, i64)>>,
}

impl DragState {
    /// Stops the spring and the edge scroll, and hides the snooze presets: the drag ended.
    pub fn stop_assists(&mut self) {
        self.spring = None;
        self.scroll = None;
        self.scroll_speed = 0.;
        self.presets = None;
    }

    /// The target the drag is over and its element's key, whether or not GPUI still has the drag.
    pub fn phase_over(&self) -> Option<(&str, &Target)> {
        self.phase.over()
    }

    /// Moves the machine on, and starts the motions its step asks for.
    pub fn step(&mut self, event: Event) -> Step {
        let lifting = matches!(event, Event::Lift(_));
        let before = self.lit_place();
        let step = self.phase.step(event);
        if lifting {
            self.stop_assists();
            self.lit.clear();
            self.lift = Transition::settled(0.);
            self.lift.retarget(1., motion::UI);
        }
        let after = self.lit_place();
        if before != after {
            if let Some(place) = before {
                self.lit.entry(place).or_default().retarget(0., motion::HOVER);
            }
            if let Some(place) = after {
                self.lit.entry(place).or_default().retarget(1., motion::HOVER);
            }
        }
        if self.phase == Phase::Idle {
            self.lit.clear();
        }
        if let Step::Land(landing) = &step {
            let mut fill = Transition::settled(1.);
            fill.retarget(0., LAND);
            self.landed = Some((landing.drag.id.clone(), fill));
        }
        step
    }

    /// The lifted row's place dimming.
    pub fn lift(&self) -> Transition {
        self.lift
    }

    /// `place`'s light as a drop target.
    pub fn lit(&self, place: &Place) -> Transition {
        self.lit.get(place).copied().unwrap_or_default()
    }

    /// The row that landed last, and its fading fill.
    pub fn landed(&self) -> Option<&(String, Transition)> {
        self.landed.as_ref()
    }

    /// The drag's machine, for the app's drawn-sidebar tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    fn lit_place(&self) -> Option<Place> {
        self.phase.over().and_then(|(_, target)| target.place())
    }

    /// The dragged session, while GPUI still has the drag. A drag let go outside every target ends with no event:
    /// GPUI only stops it.
    pub fn drag(&self, cx: &App) -> Option<&Facts> {
        self.phase.drag().filter(|_| cx.has_active_drag())
    }

    /// What the pointer is over, while a drag goes on.
    pub fn over(&self, cx: &App) -> Option<&Target> {
        self.phase
            .over()
            .map(|(_, target)| target)
            .filter(|_| cx.has_active_drag())
    }
}

impl Render for SessionDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        h_flex()
            .id("session-drag-ghost")
            .w(px(248.))
            .h(px(ROW))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(palette.border)
            .bg(palette.raised)
            .shadow_md()
            .text_size(px(ROW_TEXT))
            .text_color(palette.foreground)
            .child(glyph(Lucide::GripVertical, palette.faint).size(px(14.)))
            .child(div().flex_1().min_w(px(0.)).truncate().child(self.title.clone()))
            // Several sessions: the dragged one's title, and how many go with it.
            .when(self.count > 1, |ghost| {
                ghost.child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .rounded_full()
                        .bg(palette.primary)
                        .text_color(palette.primary_foreground)
                        .text_size(px(11.))
                        .child(SharedString::from(self.count.to_string())),
                )
            })
            // It lifts off the list: up a little and to full strength, as a menu opens.
            .with_animation(
                "session-drag-lift",
                Animation::new(motion::UI).with_easing(motion::ease_out),
                |ghost, delta| ghost.opacity(0.7 + 0.3 * delta).mt(px(2. * (1. - delta))),
            )
    }
}

/// A drop target's light: a selected fill and a soft ring over the target's whole box, at `lit`'s strength.
pub fn drop_fill(lit: Transition, id: String, palette: Palette) -> AnyElement {
    lit.draw(
        div().absolute().inset_0().rounded(px(8.)).border_1(),
        id,
        move |fill, value| {
            fill.bg(palette.selected.opacity(value))
                .border_color(palette.primary.opacity(0.45 * value))
        },
    )
}

/// The line where a dropped session lands: over the row's top edge, or under its bottom one. It grows in from the
/// title's start, so the eye finds it where the title will be. The session lands at the top level, so the line does
/// too.
pub fn drop_line(id: &str, after: bool, palette: Palette) -> impl IntoElement {
    div()
        .absolute()
        .left(px(8.))
        .right(px(8.))
        .h(px(2.))
        .when(after, |line| line.bottom(px(-1.)))
        .when(!after, |line| line.top(px(-1.)))
        .rounded_full()
        .bg(palette.primary)
        .with_animation(
            SharedString::from(format!("session-drop-line-{id}-{after}")),
            Animation::new(motion::UI).with_easing(motion::ease_out),
            |line, delta| line.opacity(delta).mr(relative(1. - delta)),
        )
}

impl Sidebar {
    /// Moves the drag's machine on by `event`. A step that changes the target may arm the spring of a folded group
    /// (`drag_edge.rs`). A drop that lands is the window's to apply (`SidebarEvent::LandSession`).
    pub fn drag_step(&mut self, event: Event, cx: &mut Context<Self>) {
        match self.session_drag.step(event) {
            Step::Same => {}
            Step::Changed => {
                self.arm_spring(cx);
                cx.notify();
            }
            Step::Land(landing) => {
                self.session_drag.stop_assists();
                cx.emit(SidebarEvent::LandSession(landing));
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn slot(top: &str, last: &str) -> RowSlot {
        RowSlot {
            project: "repo".into(),
            section: None,
            members: ["repo".to_string()].into_iter().collect(),
            listed: ["lead", "child", "other"].map(String::from).into_iter().collect(),
            top: top.into(),
            last: last.into(),
            pinned: false,
        }
    }

    #[test]
    fn a_family_takes_a_drop_before_its_top_or_after_its_last_row() {
        let family = slot("lead", "child");
        let above = family.spot("lead", false);
        assert_eq!((above.id.as_str(), above.after), ("lead", false));
        assert_eq!(family.line("lead", &above), Some(false), "over the top row's top edge");
        assert_eq!(family.line("child", &above), None);
        for (row, lower) in [("lead", true), ("child", false), ("child", true)] {
            let below = family.spot(row, lower);
            assert_eq!((below.id.as_str(), below.after), ("lead", true), "{row} {lower}");
            assert_eq!(family.line("child", &below), Some(true), "under the last row");
            assert_eq!(family.line("lead", &below), None, "never inside the family");
        }
        let other = slot("other", "other");
        assert_eq!(other.line("other", &above), None, "another family's spot");
    }
}
