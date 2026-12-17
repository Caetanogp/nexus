//! The sidebar's view: what only the sidebar holds (its folds, hovers, drags, filter and scroll) and what it asks of
//! its window ([`SidebarEvent`]). It draws through its host (`host.rs`), which the app's Workspace is.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_composer::status_marks::Marks;
use nexus_desktop_sessions::code::Aside;
use nexus_desktop_ui::folder_motion::Transition;
use nexus_desktop_ui::motion;

use crate::host::SidebarHost;
use nexus_desktop_services::model::SessionSummary;

/// What the sidebar asks of its window. A click that changes more than the sidebar says so with one of these, and the
/// Workspace does it (`on_sidebar_event`), after the sidebar's own update ends.
#[derive(Debug, Clone)]
pub enum SidebarEvent {
    /// The Assistant's row.
    OpenAssistant,
    /// The New session row.
    NewSession,
    /// The Search row.
    OpenSearch,
    /// The Inbox row.
    OpenInbox,
    /// The Artifacts row.
    OpenLibrary,
    /// The Channels row.
    OpenChannels,
    /// A bot's row (the app's `sidebar_bots.rs`), by the bot's id.
    OpenBot(String),
    /// The Bots group's "+", or its "Make a bot" row: the New bot dialog.
    NewBot,
    /// A chat's row.
    OpenChat(SessionSummary),
    /// The pointer rests on a chat's row: read the chat ahead.
    PreloadChat(String),
    /// The Archived group opened: read its rows.
    LoadArchived,
    /// The words typed in the filter changed: search the messages.
    FilterTyped,
    /// A dragged session landed.
    LandSession(Box<crate::session_drag_machine::Landing>),
    /// A dragged project landed: its projects' new order.
    ReorderProjects(Vec<String>),
    ReorderSections(Vec<String>),
    /// A dragged Gateway project landed: the Gateway projects' new order.
    ReorderGatewayProjects(Vec<String>),
    /// An action on the sidebar: a refused Gateway write's line goes (`ProjectsMode::clear_errors`).
    ClearProjectErrors,
    /// A project's head was clicked: a project just made or imported is no longer the one picked.
    ProjectHeadClicked,
    /// More's New section: a section under all the others, its name to type (`more.rs`).
    NewSection,
    /// More's Resources: the page of what sessions hold on this computer.
    OpenResources,
}

impl EventEmitter<SidebarEvent> for Sidebar {}

/// What only the sidebar holds: its folds, hovers, drags, filter and scroll. It is a view of its own, so a change here
/// draws the sidebar and not the window around it. It draws the rows from the Workspace's data (`render`), which it
/// reads when the Workspace changes, and it asks for what it cannot do itself with a [`SidebarEvent`]. The session lists
/// the rows show (`chat_sessions`) stay on `Workspace`: the chat uses them too.
pub struct Sidebar {
    /// The window, which draws the rows (`host.rs`).
    host: Rc<dyn SidebarHost>,
    _host_changed: Option<Subscription>,
    /// This view, so a handler built while the Workspace draws the rows can reach it.
    this: WeakEntity<Sidebar>,
    /// The session filter and the list's scroll (`filter.rs`).
    pub filter: crate::filter::SidebarFilter,
    /// Where the sidebar's pane put its moving marks, which the Workspace animates over it (`sidebar_marks.rs`).
    pub marks: Marks,
    /// The cue on the list's edge to a waiting session out of its sight (`edge_cue.rs`).
    pub edge_cue: Entity<crate::edge_cue::EdgeCue>,
    /// The section or project just made, which the list scrolls to when its head draws (`reveal.rs`).
    pub reveal: crate::reveal::Reveal,
    /// The sidebar's session rows, held while the pointer is on the card, and their glides (`sidebar_hold.rs`).
    pub hold: crate::hold::SidebarHold,
    /// The chat row under the pointer: its "…" shows beside its state.
    pub hovered_chat: Option<String>,
    /// Projects the person folded in the sidebar.
    pub folded_projects: std::collections::HashSet<String>,
    /// Plain projects the person folded (`sidebar_groups.rs`).
    pub folded_plain_projects: std::collections::HashSet<String>,
    /// Projects whose session list is expanded past the default five rows.
    pub project_show_all: std::collections::HashSet<String>,
    /// Sections (`sidebar_sections.rs`) whose list is expanded past the default five rows, by the section's id.
    pub section_show_all: std::collections::HashSet<String>,
    /// Each section head's ⋯ sliding in on hover, as a project head's actions do (`sidebar_sections.rs`).
    pub section_hover_motion: std::collections::HashMap<String, Transition>,
    /// Sections the person folded in the sidebar, by the section's id, kept as `folded_projects` is.
    pub folded_sections: std::collections::HashSet<String>,
    /// Each section's fold, drawn as a project's (`project_fold_motion`).
    pub section_fold_motion: std::collections::HashMap<String, Transition>,
    /// Parent sessions whose subsessions the person folded under the parent's row, by the parent's id, kept as
    /// `folded_projects` is (`session_tree::drawn`).
    pub folded_parents: std::collections::HashSet<String>,
    /// Each parent's subsessions folding under its row or unfolding, over `motion::COLLAPSE` as its caret turns
    /// (`session_tree::nest`).
    pub parent_fold_motion: std::collections::HashMap<String, Transition>,
    pub project_hover_motion: std::collections::HashMap<String, Transition>,
    pub project_fold_motion: std::collections::HashMap<String, Transition>,
    /// Deleted sessions' rows leaving the sidebar, or coming back when the delete failed (`row_exit.rs`).
    pub row_exits: nexus_desktop_ui::row_exit::RowExits,
    /// A session row being dragged in the sidebar, and where it would land (`session_drag.rs`).
    pub session_drag: crate::session_drag::DragState,
    /// A project being dragged in the sidebar, and where it would land (`project_drag.rs`).
    pub project_drag: crate::project_drag::ProjectDragState,
    /// Whether the "Archived" group is open.
    pub archived_open: bool,
    /// Board's disclosure is independent of the active view and of the sidebar width.
    pub board_folded: bool,
    /// The project whose Delete asks first, in its menu's place or its archived row's (`project_delete.rs`).
    pub project_delete: Option<String>,
    /// The "Archived" group's fold, drawn as a project's (`project_fold_motion`).
    pub archived_fold_motion: Transition,
    /// The "Snoozed" and "Settled" groups the person unfolded.
    pub open_aside: std::collections::HashSet<Aside>,
    /// Each "Snoozed" and "Settled" group's fold, drawn as a project's (`project_fold_motion`).
    pub aside_fold_motion: std::collections::HashMap<Aside, Transition>,
    /// Each history head's icon-to-chevron reveal under the pointer (`sidebar_history.rs`), keyed by the group.
    pub history_hover_motion: std::collections::HashMap<&'static str, Transition>,
    /// The More place's menu (`more.rs`).
    pub more: crate::more::MoreMenu,
    /// The folds as last kept for the next start (`folds.rs`).
    pub saved_folds: crate::folds::Folds,
    /// Which view the usage card at the foot shows, as the person picked it (`usage_card.rs`).
    pub usage_card: crate::usage_card::UsageCard,
}

impl Sidebar {
    pub fn new(
        host: Rc<dyn SidebarHost>,
        filter: crate::filter::SidebarFilter,
        marks: Marks,
        edge_cue: Entity<crate::edge_cue::EdgeCue>,
        cx: &mut Context<Self>,
    ) -> Self {
        let saved_folds = crate::folds::Folds::load();
        let mut sidebar = Sidebar {
            // The rows read the window's data, so they draw again when it changes.
            _host_changed: host.observe(cx),
            host,
            this: cx.weak_entity(),
            filter,
            marks,
            edge_cue,
            reveal: Default::default(),
            hold: Default::default(),
            hovered_chat: None,
            folded_projects: Default::default(),
            folded_plain_projects: Default::default(),
            project_show_all: Default::default(),
            section_show_all: Default::default(),
            section_hover_motion: Default::default(),
            folded_sections: Default::default(),
            section_fold_motion: Default::default(),
            folded_parents: Default::default(),
            parent_fold_motion: Default::default(),
            project_hover_motion: Default::default(),
            project_fold_motion: Default::default(),
            row_exits: Default::default(),
            session_drag: Default::default(),
            project_drag: Default::default(),
            archived_open: false,
            board_folded: false,
            project_delete: None,
            archived_fold_motion: Transition::settled(0.),
            open_aside: Default::default(),
            aside_fold_motion: Default::default(),
            history_hover_motion: Default::default(),
            more: Default::default(),
            saved_folds: Default::default(),
            usage_card: crate::usage_card::UsageCard::load(),
        };
        // The folds the person left at the last quit.
        sidebar.apply_folds(&saved_folds);
        sidebar.saved_folds = saved_folds;
        sidebar
    }

    /// This view, for an element the Workspace builds while it draws the rows.
    pub fn this(&self) -> WeakEntity<Sidebar> {
        self.this.clone()
    }

    /// A handler that changes the sidebar, for an element the Workspace builds while it draws the rows. It draws the
    /// sidebar again when `change` calls `cx.notify()`, and never the window.
    pub fn on<E: 'static>(
        &self,
        change: impl Fn(&mut Sidebar, &E, &mut Window, &mut Context<Sidebar>) + 'static,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let this = self.this.clone();
        move |event, window, cx| {
            if let Err(error) = this.update(cx, |sidebar, cx| change(sidebar, event, window, cx)) {
                eprintln!("nexus-desktop-gpui: the sidebar had no window: {error}");
            }
        }
    }

    /// A handler that asks the window for `event`.
    pub fn ask<E: 'static>(&self, event: SidebarEvent) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        self.on(move |_, _, _, cx| cx.emit(event.clone()))
    }
}

impl Sidebar {
    /// Fold project `id` (`folded`) or unfold it, its sessions folding over `motion::UI_LONG`. Its head's click and the
    /// edge cue (`edge_cue.rs`) both fold it here.
    pub fn fold_project(&mut self, id: &str, folded: bool, cx: &mut Context<Sidebar>) {
        // The next action on the sidebar clears a refused write's line.
        cx.emit(SidebarEvent::ClearProjectErrors);
        self.set_project_fold(id, folded, cx);
    }

    /// The one place `folded_projects` changes: fold or unfold project `id`, keep the folds for the next start and
    /// move its sessions. A drag that springs a project open (`drag_edge.rs`) and a deleted project
    /// ([`Sidebar::forget_projects`]) change it here too.
    pub fn set_project_fold(&mut self, id: &str, folded: bool, cx: &mut Context<Sidebar>) {
        let changed = if folded {
            self.folded_projects.insert(id.to_string())
        } else {
            self.folded_projects.remove(id)
        };
        if !changed {
            return;
        }
        if folded {
            self.project_show_all.remove(id);
        }
        self.save_folds();
        let open = !folded;
        self.project_fold_motion
            .entry(id.to_string())
            .or_insert_with(|| Transition::settled(if open { 0. } else { 1. }))
            .retarget(if open { 1. } else { 0. }, motion::UI_LONG);
        cx.notify();
    }

    /// The caret on a parent's row: fold its subsessions under it, or show them again. They fold over
    /// `motion::COLLAPSE` on the ease-out curve, as the caret turns (`disclosure`) and as a group folds; under less
    /// motion they go or come at once.
    pub fn toggle_parent_fold(&mut self, id: &str, cx: &mut Context<Sidebar>) {
        let open = self.folded_parents.remove(id);
        if !open {
            self.folded_parents.insert(id.to_string());
        }
        let target = if open { 1. } else { 0. };
        let fold = self
            .parent_fold_motion
            .entry(id.to_string())
            .or_insert_with(|| Transition::settled(1. - target));
        if cx.reduce_motion() {
            *fold = Transition::settled(target);
        } else {
            fold.retarget(target, motion::COLLAPSE);
        }
        cx.notify();
    }

    /// The parents whose subsessions are out of sight (`session_tree::drawn`): folded, and done folding. One still
    /// folding keeps its rows until its motion ends.
    pub fn parents_out_of_sight(&self) -> std::collections::HashSet<String> {
        self.folded_parents
            .iter()
            .filter(|id| !self.parent_fold_motion.get(*id).is_some_and(|fold| fold.visible()))
            .cloned()
            .collect()
    }

    /// How far parent `id`'s subsessions are unfolded now: 1 open, 0 folded away.
    pub fn parent_unfolded(&self, id: &str) -> f32 {
        self.parent_fold_motion
            .get(id)
            .map_or(if self.folded_parents.contains(id) { 0. } else { 1. }, |fold| {
                fold.current().clamp(0., 1.)
            })
    }

    /// Whether a parent's subsessions are folding or unfolding: the sidebar draws each frame until they rest, as
    /// their heights are added up as it draws.
    pub fn parents_moving(&self) -> bool {
        self.parent_fold_motion.values().any(|fold| fold.moving())
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        nexus_desktop_services::measure::renders::sidebar();
        // The marks the sidebar shows now replace the ones it showed when it last drew.
        self.marks.clear();
        let host = self.host.clone();
        host.render_panel(self, window, cx)
            .unwrap_or_else(|| div().into_any_element())
    }
}

impl Sidebar {
    /// Fold section `id` (`folded`) or unfold it, as `fold_project` does a project: its rows fold over
    /// `motion::UI_LONG`. Its head's click, a drag resting on it (`drag_edge.rs`) and the edge cue
    /// (`edge_cue.rs`) fold it here.
    pub fn fold_section(&mut self, id: &str, folded: bool, cx: &mut Context<Sidebar>) {
        // The next action on the sidebar clears a refused write's line.
        cx.emit(SidebarEvent::ClearProjectErrors);
        let changed = if folded {
            self.folded_sections.insert(id.to_string())
        } else {
            self.folded_sections.remove(id)
        };
        if !changed {
            return;
        }
        if folded {
            self.section_show_all.remove(id);
        }
        self.save_folds();
        let open = !folded;
        self.section_fold_motion
            .entry(id.to_string())
            .or_insert_with(|| Transition::settled(if open { 0. } else { 1. }))
            .retarget(if open { 1. } else { 0. }, motion::UI_LONG);
        cx.notify();
    }
}
