//! The cue on the sidebar list's edge that points to a session that needs the person out of the list's sight: below
//! or above its scrolled view, or inside a folded project or section. A session
//! that needs the person keeps its place in the list, so its row can sit below the fold.
//!
//! The list already records where each waiting mark lands (`sidebar_marks.rs`): a waiting session's row, and a folded
//! project's head that shows a wait inside it. A probe in this view reads those places after the list's prepaint, and
//! asks for an update only when they changed. The rule (`out_of_view`, in the sidebar crate) is a plain function. The cue is a view of its
//! own, so its entrance redraws only itself.

use crate::workspace::glass::FloatingGround;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::session_drop::Place;
use super::sidebar::ROW_TEXT;
use super::sidebar_host::SidebarHost;
use super::sidebar_marks::Marks;
use super::{Workspace, glyph};
use crate::code::{CodeSession, Status};
use crate::i18n::tr;
use crate::motion;
use crate::palette::Palette;
pub(super) use nexus_desktop_sidebar::edge_cue::{
    Cue, Edge, Snapshot, Spot, Target, offset_to_show, out_of_view, place,
};

#[cfg(test)]
#[path = "sidebar_edge_cue_tests.rs"]
mod tests;

/// How far the cue rises as it comes in.
const RISE: f32 = 4.;
/// The still dot before "Needs you".
const DOT: f32 = 6.;
/// The mark id a folded project's head gives its state (`sidebar.rs`, `render_projects`).
const PROJECT_MARK: &str = "project-";
/// The mark id a folded section's head gives its state (`sidebar_sections.rs`, `render_section_head`).
pub(super) const SECTION_MARK: &str = "section-";
/// How long a folded project may take to unfold before its session opens anyway.
const UNFOLD_WAIT: Duration = Duration::from_millis(600);

/// The cue's view, drawn over the sidebar's pane after its moving marks (`sidebar.rs`, `render_sidebar`).
pub(super) struct EdgeCue {
    /// The window, which knows the sessions behind the marks and goes to them (`sidebar_host.rs`).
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
    pub(super) fn new(host: Rc<dyn SidebarHost>, marks: &Marks, list: &ScrollHandle, cx: &mut App) -> Entity<Self> {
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
    #[cfg(test)]
    pub(super) fn shown(&self) -> Option<&Cue> {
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

impl Workspace {
    /// The cue for what the list showed at its last prepaint; None when no waiting session is out of sight, or while a
    /// search narrows the list.
    pub(super) fn edge_cue(&self, snapshot: &Snapshot, cx: &App) -> Option<Cue> {
        let list = snapshot.list;
        if snapshot.filtering || list.size.height <= px(0.) {
            return None;
        }
        let targets = self.waiting_targets(&snapshot.marks, cx);
        let spots: Vec<Spot> = targets.iter().map(|target| target.spot).collect();
        let out = out_of_view(&spots, list.top().into(), list.bottom().into())?;
        Some(Cue {
            edge: out.edge,
            count: out.count,
            target: targets[out.nearest].clone(),
            place: place(out.edge, list, snapshot.frame),
        })
    }

    /// The Code sessions that need the person behind the list's waiting marks, in list order: a session's row, or each
    /// waiting session of a folded project, at its head. Other waiting marks (a server's) name no session.
    fn waiting_targets(&self, marks: &[(SharedString, Bounds<Pixels>)], cx: &App) -> Vec<Target> {
        let mut targets = Vec::new();
        let mut taken = HashSet::new();
        let waiting = |session: &CodeSession| self.session_mark(session, cx) == Status::NeedsYou;
        let sidebar = self.sidebar.state(cx);
        for (id, bounds) in marks {
            let folded = id
                .strip_prefix(PROJECT_MARK)
                .filter(|project| sidebar.folded_projects.contains(*project));
            let folded_section = id
                .strip_prefix(SECTION_MARK)
                .filter(|section| sidebar.folded_sections.contains(*section));
            if let Some(project) = folded {
                let name = self.project_name(project);
                for session in self.repo_sessions(project).filter(|session| waiting(session)) {
                    if taken.insert(session.id.clone()) {
                        targets.push(Target {
                            session: session.id.clone(),
                            title: session.title.clone().into(),
                            project: name.clone(),
                            folded: Some(Place::Project(project.to_string())),
                            spot: Spot::of(*bounds, true),
                        });
                    }
                }
            } else if let Some(section) = folded_section {
                let name: SharedString = self
                    .groups
                    .groups
                    .sections()
                    .iter()
                    .find(|one| one.id == section)
                    .map(|one| one.name.clone().into())
                    .unwrap_or_default();
                for session in self.section_sessions_listed(section).filter(|session| waiting(session)) {
                    if taken.insert(session.id.clone()) {
                        targets.push(Target {
                            session: session.id.clone(),
                            title: session.title.clone().into(),
                            project: name.clone(),
                            folded: Some(Place::Section(section.to_string())),
                            spot: Spot::of(*bounds, true),
                        });
                    }
                }
            } else if let Some(session) = self.session_by_id(id).filter(|session| waiting(session))
                && taken.insert(session.id.clone())
            {
                targets.push(Target {
                    session: session.id.clone(),
                    title: session.title.clone().into(),
                    project: self.project_name(&session.project_id),
                    folded: None,
                    spot: Spot::of(*bounds, false),
                });
            }
        }
        targets
    }

    /// The listed sessions of the repository whose sidebar project `lead` leads (`repo_groups.rs`): every copy's.
    fn repo_sessions<'a>(&'a self, lead: &str) -> impl Iterator<Item = &'a CodeSession> + 'a {
        let key = self
            .projects
            .iter()
            .find(|project| project.id == lead)
            .and_then(|project| super::repo_groups::repo_key(&project.remotes));
        let lead = lead.to_string();
        self.projects
            .iter()
            .filter(move |project| {
                project.id == lead
                    || key
                        .as_ref()
                        .is_some_and(|key| super::repo_groups::repo_key(&project.remotes).as_ref() == Some(key))
            })
            .flat_map(|project| project.sessions.iter())
            .filter(|session| !session.archived && !session.settled && session.snoozed_until.is_none())
    }

    /// The listed sessions filed in section `id` (`session_sections.rs`), from any project.
    fn section_sessions_listed<'a>(&'a self, id: &str) -> impl Iterator<Item = &'a CodeSession> + 'a {
        let id = id.to_string();
        self.projects
            .iter()
            .flat_map(|project| project.sessions.iter())
            .filter(|session| !session.archived && !session.settled && session.snoozed_until.is_none())
            .filter(move |session| {
                self.groups
                    .groups
                    .section_of(&session.id)
                    .is_some_and(|section| section.id == id)
            })
    }

    pub(super) fn project_name(&self, id: &str) -> SharedString {
        self.projects
            .iter()
            .find(|project| project.id == id)
            .map(|project| SharedString::from(project.name.clone()))
            .unwrap_or_default()
    }

    /// Bring a waiting session's row into the list's view and open it, as a click on its row does.
    pub(super) fn go_to_waiting(
        &mut self,
        target: &Target,
        list: &ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target.folded.is_none() {
            let view = list.bounds();
            let offset = list.offset();
            let y = offset_to_show(
                offset.y.into(),
                list.max_offset().y.into(),
                target.spot,
                view.top().into(),
                view.bottom().into(),
            );
            list.set_offset(point(offset.x, px(y)));
        }
        self.open_code(&target.session, window, cx);
        cx.notify();
    }
}
