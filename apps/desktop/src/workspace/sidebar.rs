//! The sidebar, as the Nexus app draws it (Nexus UI's `shell.tsx` with the desktop's `DesktopSidebar`, v5 tokens in
//! `ui/src/app/app/v5/shell.css`): the organization, the places (the Assistant first with an agent API, then New
//! session, Search, Inbox and Artifacts), the projects and Recents (`sidebar_groups.rs`), and the person at the foot.
//! It is a card on the window's ground, 8 px in from the window's edges (Frost, `frost.rs`), with no border, and slides
//! shut and open (Cmd+B, or Ctrl+B). A hairline sets the groups off from the places only while the groups are
//! scrolled, as Finder and Notes do, so no row is cut against "Artifacts".

use crate::workspace::MenuTrigger;
use crate::workspace::glass::FloatingGround;
use crate::workspace::menu_item_hover;
use crate::workspace::overlay::{Overlay, OverlaySlot};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::code_dock::menu_box;
use super::projects_mode;
use super::{SettingsSection, ThemeChoice, View, Workspace, glyph, initials};
use crate::code::{self, Status};
use crate::i18n::tr;
use crate::motion;
use crate::palette::Palette;

#[cfg(test)]
#[path = "cloud_child_tree_tests.rs"]
mod cloud_child_tree_tests;
#[cfg(test)]
#[path = "project_gap_tests.rs"]
mod project_gap_tests;
#[cfg(test)]
#[path = "session_name_tests.rs"]
mod session_name_tests;
#[cfg(test)]
#[path = "sidebar_view_tests.rs"]
mod view_tests;

#[cfg(test)]
#[path = "project_row_count_tests.rs"]
mod project_row_count_tests;

/// A row in Recent: a chat, or a session in the empty workspace (`CodeProject::empty_workspace`), which is a session
/// with no project like a chat is.
#[derive(Clone, Copy)]
pub(super) enum RecentRow<'a> {
    Chat(&'a crate::model::SessionSummary),
    Code(&'a code::CodeSession),
}

impl RecentRow<'_> {
    fn at_ms(&self) -> Option<i64> {
        match self {
            RecentRow::Chat(chat) => chat.at_ms,
            RecentRow::Code(session) => Some(session.updated_at),
        }
    }

    pub(super) fn open(&self) -> super::sidebar_filter::Open {
        match self {
            RecentRow::Chat(chat) => super::sidebar_filter::Open::Chat(chat.id.clone()),
            RecentRow::Code(session) => super::sidebar_filter::Open::Code(session.id.clone()),
        }
    }
}

/// Recent's rows, newest first: the chats and the sessions with no project, in one list.
pub(super) fn recent_rows<'a>(
    chats: Vec<&'a crate::model::SessionSummary>,
    loose: Vec<&'a code::CodeSession>,
) -> Vec<RecentRow<'a>> {
    let mut rows: Vec<RecentRow<'a>> = chats
        .into_iter()
        .map(RecentRow::Chat)
        .chain(loose.into_iter().map(RecentRow::Code))
        .collect();
    // Stable: chats keep their own order among equal times.
    rows.sort_by_key(|row| std::cmp::Reverse(row.at_ms().unwrap_or(i64::MIN)));
    rows
}

/// What the window needs of the sidebar to lay itself out, and the sidebar's view. `Workspace` has one, `sidebar`.
/// The card's width and whether it is open move the main pane, so they live where the layout reads them; everything
/// else the sidebar holds is in [`Sidebar`], which a hover, a fold or a drag in the sidebar notifies alone.
pub(super) struct SidebarFrame {
    /// The sidebar, a view of its own: it draws again when it changes, not the whole window.
    pub(super) view: Entity<Sidebar>,
    /// Whether the card is open.
    pub(super) open: bool,
    pub(super) size: super::sidebar_resize::SidebarSize,
    /// How often the sidebar was toggled: its animation's id, so each toggle plays once and launch plays none.
    pub(super) toggles: usize,
}

impl SidebarFrame {
    /// The sidebar's state, for reading outside its own draw. Not while the sidebar draws: it is borrowed then, and the
    /// helpers its draw calls take it as an argument instead.
    pub(super) fn state<'a>(&self, cx: &'a App) -> &'a Sidebar {
        self.view.read(cx)
    }

    /// Change the sidebar's state. It does not draw again by itself: call `cx.notify()` on the context it gives, which
    /// draws the sidebar and nothing else.
    pub(super) fn edit<R>(&self, cx: &mut App, change: impl FnOnce(&mut Sidebar, &mut Context<Sidebar>) -> R) -> R {
        self.view.update(cx, change)
    }
}

/// What the sidebar asks of its window. A click that changes more than the sidebar says so with one of these, and the
/// Workspace does it (`on_sidebar_event`), after the sidebar's own update ends.
#[derive(Debug, Clone)]
pub(super) enum SidebarEvent {
    /// The Assistant's row.
    OpenAssistant,
    /// The New session row.
    NewSession,
    /// The Search row.
    OpenSearch,
    /// The Inbox row.
    OpenInbox,
    OpenChannels,
    /// The Artifacts row.
    OpenLibrary,
    /// A chat's row.
    OpenChat(crate::model::SessionSummary),
    /// The pointer rests on a chat's row: read the chat ahead.
    PreloadChat(String),
    /// The Archived group opened: read its rows.
    LoadArchived,
    /// The words typed in the filter changed: search the messages.
    FilterTyped,
    /// A dragged session landed.
    LandSession(Box<super::session_drag_machine::Landing>),
    /// A dragged project landed: its projects' new order.
    ReorderProjects(Vec<String>),
    ReorderSections(Vec<String>),
    /// A dragged Gateway project landed: the Gateway projects' new order.
    ReorderGatewayProjects(Vec<String>),
    /// An action on the sidebar: a refused Gateway write's line goes (`ProjectsMode::clear_errors`).
    ClearProjectErrors,
    /// A project's head was clicked: a project just made or imported is no longer the one picked.
    ProjectHeadClicked,
    /// More's New section: a section under all the others, its name to type (`sidebar_more.rs`).
    NewSection,
}

impl EventEmitter<SidebarEvent> for Sidebar {}

/// What only the sidebar holds: its folds, hovers, drags, filter and scroll. It is a view of its own, so a change here
/// draws the sidebar and not the window around it. It draws the rows from the Workspace's data (`render`), which it
/// reads when the Workspace changes, and it asks for what it cannot do itself with a [`SidebarEvent`]. The session lists
/// the rows show (`chat_sessions`) stay on `Workspace`: the chat uses them too.
pub(super) struct Sidebar {
    workspace: WeakEntity<Workspace>,
    _workspace_changed: Subscription,
    /// This view, so a handler built while the Workspace draws the rows can reach it.
    this: WeakEntity<Sidebar>,
    /// The session filter and the list's scroll ([`super::sidebar_filter`]).
    pub(super) filter: super::sidebar_filter::SidebarFilter,
    /// Where the sidebar's pane put its moving marks, which the Workspace animates over it (`sidebar_marks.rs`).
    pub(super) marks: super::sidebar_marks::Marks,
    /// The cue on the list's edge to a waiting session out of its sight (`sidebar_edge_cue.rs`).
    pub(super) edge_cue: Entity<super::sidebar_edge_cue::EdgeCue>,
    /// The section or project just made, which the list scrolls to when its head draws (`sidebar_reveal.rs`).
    pub(super) reveal: super::sidebar_reveal::Reveal,
    /// The sidebar's session rows, held while the pointer is on the card, and their glides (`sidebar_hold.rs`).
    pub(super) hold: super::sidebar_hold::SidebarHold,
    /// The chat row under the pointer: its "…" shows beside its state.
    pub(super) hovered_chat: Option<String>,
    /// Projects the person folded in the sidebar.
    pub(super) folded_projects: std::collections::HashSet<String>,
    /// Plain projects the person folded (`sidebar_groups.rs`).
    pub(super) folded_plain_projects: std::collections::HashSet<String>,
    /// Projects whose session list is expanded past the default five rows.
    pub(super) project_show_all: std::collections::HashSet<String>,
    /// Sections (`sidebar_sections.rs`) whose list is expanded past the default five rows, by the section's id.
    pub(super) section_show_all: std::collections::HashSet<String>,
    /// Each section head's ⋯ sliding in on hover, as a project head's actions do (`sidebar_sections.rs`).
    pub(super) section_hover_motion: std::collections::HashMap<String, super::folder_motion::Transition>,
    /// Sections the person folded in the sidebar, by the section's id, kept as `folded_projects` is.
    pub(super) folded_sections: std::collections::HashSet<String>,
    /// Each section's fold, drawn as a project's (`project_fold_motion`).
    pub(super) section_fold_motion: std::collections::HashMap<String, super::folder_motion::Transition>,
    /// Parent sessions whose subsessions the person folded under the parent's row, by the parent's id, kept as
    /// `folded_projects` is (`session_tree::drawn`).
    pub(super) folded_parents: std::collections::HashSet<String>,
    /// Each parent's subsessions folding under its row or unfolding, over `motion::COLLAPSE` as its caret turns
    /// (`session_tree::nest`).
    pub(super) parent_fold_motion: std::collections::HashMap<String, super::folder_motion::Transition>,
    pub(super) project_hover_motion: std::collections::HashMap<String, super::folder_motion::Transition>,
    pub(super) project_fold_motion: std::collections::HashMap<String, super::folder_motion::Transition>,
    /// Deleted sessions' rows leaving the sidebar, or coming back when the delete failed (`row_exit.rs`).
    pub(super) row_exits: super::row_exit::RowExits,
    /// A session row being dragged in the sidebar, and where it would land (`session_drag.rs`).
    pub(super) session_drag: super::session_drag::DragState,
    /// A project being dragged in the sidebar, and where it would land (`project_drag.rs`).
    pub(super) project_drag: super::project_drag::ProjectDragState,
    /// Whether the "Archived" group is open.
    pub(super) archived_open: bool,
    /// The project whose Delete asks first, in its menu's place or its archived row's (`project_delete.rs`).
    pub(super) project_delete: Option<String>,
    /// The "Archived" group's fold, drawn as a project's (`project_fold_motion`).
    pub(super) archived_fold_motion: super::folder_motion::Transition,
    /// The "Snoozed" and "Settled" groups the person unfolded.
    pub(super) open_aside: std::collections::HashSet<crate::code::Aside>,
    /// Each "Snoozed" and "Settled" group's fold, drawn as a project's (`project_fold_motion`).
    pub(super) aside_fold_motion: std::collections::HashMap<crate::code::Aside, super::folder_motion::Transition>,
    /// Each history head's icon-to-chevron reveal under the pointer (`sidebar_history.rs`), keyed by the group.
    pub(super) history_hover_motion: std::collections::HashMap<&'static str, super::folder_motion::Transition>,
    /// The More place's menu (`sidebar_more.rs`).
    pub(super) more: super::sidebar_more::MoreMenu,
    /// The folds as last kept for the next start (`sidebar_folds.rs`).
    pub(super) saved_folds: super::sidebar_folds::Folds,
}

impl Sidebar {
    pub(super) fn new(
        workspace: &Entity<Workspace>,
        filter: super::sidebar_filter::SidebarFilter,
        marks: super::sidebar_marks::Marks,
        edge_cue: Entity<super::sidebar_edge_cue::EdgeCue>,
        cx: &mut Context<Self>,
    ) -> Self {
        let saved_folds = super::sidebar_folds::Folds::load();
        let mut sidebar = Sidebar {
            // The rows read the Workspace's data, so they draw again when it changes.
            _workspace_changed: cx.observe(workspace, |_, _, cx| cx.notify()),
            workspace: workspace.downgrade(),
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
            project_delete: None,
            archived_fold_motion: super::folder_motion::Transition::settled(0.),
            open_aside: Default::default(),
            aside_fold_motion: Default::default(),
            history_hover_motion: Default::default(),
            more: Default::default(),
            saved_folds: Default::default(),
        };
        // The folds the person left at the last quit.
        saved_folds.apply(&mut sidebar);
        sidebar.saved_folds = saved_folds;
        sidebar
    }

    /// A handler that changes the sidebar, for an element the Workspace builds while it draws the rows. It draws the
    /// sidebar again when `change` calls `cx.notify()`, and never the window.
    pub(super) fn on<E: 'static>(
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
    pub(super) fn ask<E: 'static>(&self, event: SidebarEvent) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        self.on(move |_, _, _, cx| cx.emit(event.clone()))
    }
}

impl Sidebar {
    /// Fold project `id` (`folded`) or unfold it, its sessions folding over `motion::UI_LONG`. Its head's click and the
    /// edge cue (`sidebar_edge_cue.rs`) both fold it here.
    pub(super) fn fold_project(&mut self, id: &str, folded: bool, cx: &mut Context<Sidebar>) {
        // The next action on the sidebar clears a refused write's line.
        cx.emit(SidebarEvent::ClearProjectErrors);
        self.set_project_fold(id, folded, cx);
    }

    /// The one place `folded_projects` changes: fold or unfold project `id`, keep the folds for the next start and
    /// move its sessions. A drag that springs a project open (`session_drag_edge.rs`) and a deleted project
    /// ([`Sidebar::forget_projects`]) change it here too.
    pub(super) fn set_project_fold(&mut self, id: &str, folded: bool, cx: &mut Context<Sidebar>) {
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
            .or_insert_with(|| super::folder_motion::Transition::settled(if open { 0. } else { 1. }))
            .retarget(if open { 1. } else { 0. }, motion::UI_LONG);
        cx.notify();
    }

    /// The caret on a parent's row: fold its subsessions under it, or show them again. They fold over
    /// `motion::COLLAPSE` on the ease-out curve, as the caret turns (`disclosure`) and as a group folds; under less
    /// motion they go or come at once.
    pub(super) fn toggle_parent_fold(&mut self, id: &str, cx: &mut Context<Sidebar>) {
        let open = self.folded_parents.remove(id);
        if !open {
            self.folded_parents.insert(id.to_string());
        }
        let target = if open { 1. } else { 0. };
        let fold = self
            .parent_fold_motion
            .entry(id.to_string())
            .or_insert_with(|| super::folder_motion::Transition::settled(1. - target));
        if cx.reduce_motion() {
            *fold = super::folder_motion::Transition::settled(target);
        } else {
            fold.retarget(target, motion::COLLAPSE);
        }
        cx.notify();
    }

    /// The parents whose subsessions are out of sight (`session_tree::drawn`): folded, and done folding. One still
    /// folding keeps its rows until its motion ends.
    pub(super) fn parents_out_of_sight(&self) -> std::collections::HashSet<String> {
        self.folded_parents
            .iter()
            .filter(|id| !self.parent_fold_motion.get(*id).is_some_and(|fold| fold.visible()))
            .cloned()
            .collect()
    }

    /// How far parent `id`'s subsessions are unfolded now: 1 open, 0 folded away.
    pub(super) fn parent_unfolded(&self, id: &str) -> f32 {
        self.parent_fold_motion
            .get(id)
            .map_or(if self.folded_parents.contains(id) { 0. } else { 1. }, |fold| {
                fold.current().clamp(0., 1.)
            })
    }

    /// Whether a parent's subsessions are folding or unfolding: the sidebar draws each frame until they rest, as
    /// their heights are added up as it draws.
    pub(super) fn parents_moving(&self) -> bool {
        self.parent_fold_motion.values().any(|fold| fold.moving())
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        super::pane::drawn::record(super::pane::Region::Sidebar);
        crate::measure::renders::sidebar();
        let Some(workspace) = self.workspace.upgrade() else {
            return div().into_any_element();
        };
        // The marks the sidebar shows now replace the ones it showed when it last drew.
        self.marks.clear();
        let this = &*self;
        workspace.update(cx, |workspace, cx| {
            let palette = Palette::for_choice(workspace.theme, window.appearance());
            workspace
                .render_sidebar_panel(this, palette, window, cx)
                .into_any_element()
        })
    }
}

/// Rows: 32px high, 13.5px text (`.nav-link`, `.wb-thread`).
pub(super) const ROW: f32 = 32.;
pub(super) const ROW_TEXT: f32 = 13.5;
/// Where a project's session titles start, inside the row: under the project's name. Rows have no icon before
/// the title, so the title takes the place the state mark had.
pub(super) const SESSION_INDENT: f32 = 32.;
/// A linked session's row, inside its parent's line (`session_tree::nest`, 18px in): its title 16px past its parent's.
pub(super) const CHILD_INDENT: f32 = 30.;

/// The new-chat shortcut as this platform writes it.
const NEW_HINT: &str = if cfg!(target_os = "macos") { "⌘ N" } else { "Ctrl N" };
/// The search palette's shortcut as this platform writes it (`FindChat`).
const SEARCH_HINT: &str = if cfg!(target_os = "macos") { "⌘ K" } else { "Ctrl K" };
/// The Assistant's shortcut as this platform writes it (`main.rs` binds it to `OpenAssistant`).
pub(super) const ASSISTANT_HINT: &str = if cfg!(target_os = "macos") { "⌘ J" } else { "Ctrl J" };
/// A new conversation's shortcut (`main.rs` binds it to `NewConversation`).
pub(super) const NEW_CONVERSATION_HINT: &str = if cfg!(target_os = "macos") {
    "⇧ ⌘ J"
} else {
    "Ctrl Shift J"
};

impl Workspace {
    /// What the sidebar asked for (`SidebarEvent`): the window does it, as the sidebar's own update has ended.
    pub(super) fn on_sidebar_event(&mut self, event: &SidebarEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            SidebarEvent::OpenAssistant => self.open_agent(None, window, cx),
            SidebarEvent::NewSession => self.start_new_session(window, cx),
            SidebarEvent::OpenSearch => self.open_palette(window, cx),
            SidebarEvent::OpenChannels => super::channels::ChannelsOpen::open(self, window, cx),
            SidebarEvent::OpenInbox => self.open_inbox(window, cx),
            SidebarEvent::OpenLibrary => self.open_library(window, cx),
            SidebarEvent::OpenChat(chat) => self.open(chat, window, cx),
            SidebarEvent::PreloadChat(id) => self.preload_chat(id, cx),
            SidebarEvent::LoadArchived => self.load_archived(cx),
            SidebarEvent::FilterTyped => self.filter_search(cx),
            SidebarEvent::LandSession(landing) => self.land_session(&landing.drag, &landing.target, &landing.plan, cx),
            SidebarEvent::ReorderSections(order) => {
                self.groups.groups.set_section_order(order);
                self.save_groups();
                cx.notify();
            }
            SidebarEvent::ReorderProjects(order) => {
                self.groups.groups.set_project_order(order.clone());
                self.save_groups();
                cx.notify();
            }
            SidebarEvent::ReorderGatewayProjects(order) => {
                self.groups.groups.set_gateway_order(order.clone());
                self.save_groups();
                cx.notify();
            }
            SidebarEvent::ClearProjectErrors => {
                // Only a line that went redraws the window: a fold with no error stays the sidebar's own redraw.
                if self.org_scope.projects_mode.update(cx, |mode, _| mode.clear_errors()) {
                    cx.notify();
                }
            }
            SidebarEvent::ProjectHeadClicked => {
                self.org_scope.projects_mode.update(cx, |mode, _| mode.set_made(None));
                cx.notify();
            }
            SidebarEvent::NewSection => self.new_section(None, window, cx),
        }
    }

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.sidebar.open;
        let sidebar_width = self.sidebar_width();
        let (marks, edge_cue) = {
            let sidebar = self.sidebar.state(cx);
            (sidebar.marks.overlay(), sidebar.edge_cue.clone())
        };
        // The panel keeps its width inside and is clipped by its frame, so the text does not rewrap while it moves.
        // It is a cached view of its own (`Sidebar`): a page's frame does not lay it out again. It lies on the card
        // (`render_sidebar_card`), inset from the window's left and bottom, with a gap to the main pane.
        let frame = div()
            .id("sidebar-frame")
            .debug_selector(|| "session-sidebar".into())
            .relative()
            .h_full()
            .flex_none()
            .overflow_hidden()
            .pl(px(crate::frost::INSET))
            .pr(px(crate::frost::INSET))
            .pb(px(crate::frost::INSET))
            .when(self.panes.is_some(), |frame| {
                let mut style = StyleRefinement::default();
                style.size.width = Some(px(sidebar_width).into());
                style.size.height = Some(relative(1.).into());
                frame.child(self.sidebar.view.clone().cached(style))
            })
            // A running or waiting session's mark moves over the pane, so the pane stays as it was drawn.
            .when(self.panes.is_some(), |frame| {
                // Over the marks: the cue to a waiting session out of the list's sight (`sidebar_edge_cue.rs`).
                frame.child(marks).child(edge_cue)
            })
            .when(open, |frame| frame.child(self.render_sidebar_resize(cx)));
        let width = move |delta: f32| (sidebar_width + crate::frost::GUTTER) * if open { delta } else { 1. - delta };
        if self.sidebar.toggles == 0 {
            frame.w(px(width(1.))).into_any_element()
        } else {
            frame
                .with_animation(
                    ("sidebar", self.sidebar.toggles),
                    Animation::new(motion::PANEL).with_easing(motion::ease_out),
                    move |frame, delta| frame.w(px(width(delta))),
                )
                .into_any_element()
        }
    }

    /// The sidebar's card (Frost): from under the window's head to the window's foot, `frost::INSET` in from its top,
    /// left and bottom. It grows and shrinks with the sidebar, and fades as it shuts. None while signed out.
    pub(super) fn render_sidebar_card(&self, look: crate::frost::Look) -> Option<AnyElement> {
        use crate::frost::INSET;
        if !(self.workspace_open() || matches!(self.auth, super::Auth::Restoring))
            || (!self.sidebar.open && self.sidebar.toggles == 0)
        {
            return None;
        }
        let open = self.sidebar.open;
        let sidebar_width = self.sidebar_width();
        let card = div()
            .absolute()
            .top(px(INSET))
            .bottom(px(INSET))
            .left(px(INSET))
            .child(super::backdrop::card_glass())
            .child(crate::frost::panel(look));
        if self.sidebar.toggles == 0 {
            return Some(card.w(px(sidebar_width)).into_any_element());
        }
        Some(
            card.with_animation(
                ("sidebar-card", self.sidebar.toggles),
                Animation::new(motion::PANEL).with_easing(motion::ease_out),
                move |card, delta| {
                    let shown = if open { delta } else { 1. - delta };
                    card.w(px(sidebar_width * shown)).opacity(shown)
                },
            )
            .into_any_element(),
        )
    }

    /// The window's ground around the sidebar card (`frost::Look::veil`), over the wash: everything but the card, so
    /// the gutters around the card match the pane and only the card shows the desktop more. It follows the card as the
    /// sidebar opens and shuts. None on Opaque, where the wash is the same solid color. It leaves out the strip a Code
    /// session's transcript paints itself at its foot, as the wash does (`foot_fade.rs`).
    pub(super) fn render_pane_ground(&self, look: crate::frost::Look) -> Option<AnyElement> {
        use super::foot_fade::paint_ground;
        use crate::frost::INSET;
        if look.wash == look.veil {
            return None;
        }
        let veil = look.veil;
        if !matches!(self.auth, super::Auth::SignedIn | super::Auth::Restoring)
            || (!self.sidebar.open && self.sidebar.toggles == 0)
        {
            let ground = canvas(
                |_, _, _| {},
                move |bounds, _, window, _| paint_ground(window, |window| window.paint_quad(fill(bounds, veil))),
            );
            return Some(ground.absolute().inset_0().into_any_element());
        }
        let open = self.sidebar.open;
        let sidebar_width = self.sidebar_width();
        let ring = canvas(
            |_, _, _| {},
            move |card, _, window, _| {
                paint_ground(window, |window| crate::frost::paint_around_panel(card, veil, window))
            },
        )
        .size_full();
        let around = div()
            .absolute()
            .top(px(INSET))
            .bottom(px(INSET))
            .left(px(INSET))
            .child(ring);
        if self.sidebar.toggles == 0 {
            return Some(around.w(px(sidebar_width)).into_any_element());
        }
        Some(
            around
                .with_animation(
                    ("pane-ground", self.sidebar.toggles),
                    Animation::new(motion::PANEL).with_easing(motion::ease_out),
                    move |around, delta| around.w(px(sidebar_width * if open { delta } else { 1. - delta })),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_sidebar_panel(
        &self,
        sb: &Sidebar,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Settings takes the sidebar's place with its own nav, as the Nexus app does, and gives the page the room.
        if let View::Settings(section) = &self.view {
            return self.render_settings_nav(*section, palette, window, cx);
        }
        let chat_selected = (matches!(self.view, View::Chat) && self.open_chat.head(cx).id().is_none())
            || matches!(self.view, View::NewCode);
        let library_selected = matches!(self.view, View::Library);
        let scrolled = sb.filter.scroll.offset().y < px(0.);
        let selecting = self.selecting(sb);
        v_flex()
            .w(px(self.sidebar_width()))
            .h_full()
            .child(self.render_org(palette, cx))
            .child(
                v_flex()
                    .px(px(8.))
                    .gap(px(1.))
                    // The Assistant first, above New session, with the Nexus mark and its state (brand v5 A21). Only
                    // with an agent API, as the Nexus app's `sidebar-places.tsx` (`agent/gate.tsx`).
                    .when(self.assistant_available(), |places| {
                        let row = self.assistant.row;
                        places.child(
                            place_row_with(
                                "your-agent",
                                assistant_mark(row.thinking, palette),
                                tr("Nexus"),
                                matches!(self.view, View::Page(crate::pages::PageId::Agent)),
                                palette,
                            )
                            .child(assistant_state(row, self.assistant.paused, palette))
                            .on_click(sb.ask(SidebarEvent::OpenAssistant)),
                        )
                    })
                    .child(
                        place_row(
                            "new-session",
                            Lucide::SquarePen,
                            tr("New session"),
                            chat_selected,
                            palette,
                        )
                        // Online teammates take the hint's place, as the web's home row puts them in its `meta`.
                        .map(|row| match self.render_online_stack(palette, cx) {
                            Some(stack) => row.child(stack),
                            None => row.child(shortcut_hint(NEW_HINT, palette)),
                        })
                        .on_click(sb.ask(SidebarEvent::NewSession)),
                    )
                    // Search, third among the places; the same palette the head's icon opens.
                    .child(
                        place_row(
                            "search",
                            Lucide::Search,
                            tr("Search"),
                            self.overlay.palette().is_some(),
                            palette,
                        )
                        .child(shortcut_hint(SEARCH_HINT, palette))
                        .on_click(sb.ask(SidebarEvent::OpenSearch)),
                    )
                    .children(self.account_gateway().is_some().then(|| {
                        place_row(
                            "inbox",
                            Lucide::Inbox,
                            tr("Inbox"),
                            matches!(self.view, View::Inbox),
                            palette,
                        )
                        .when(self.inbox_state.unread > 0, |row| {
                            row.child(count(self.inbox_state.unread, palette))
                        })
                        .on_click(sb.ask(SidebarEvent::OpenInbox))
                    }))
                    .children(self.account_gateway().is_some().then(|| {
                        place_row(
                            "artifacts",
                            Lucide::FileText,
                            tr("Artifacts"),
                            library_selected,
                            palette,
                        )
                        .on_click(sb.ask(SidebarEvent::OpenLibrary))
                    }))
                    .children(
                        (self.account_gateway().is_some() && crate::services::config::board_url().is_some()).then(
                            || {
                                place_row(
                                    "channels",
                                    Lucide::MessageCircle,
                                    tr("Channels"),
                                    self.overlay.channels().is_some(),
                                    palette,
                                )
                                .on_click(sb.ask(SidebarEvent::OpenChannels))
                            },
                        ),
                    )
                    // More, last: Find a session and the sidebar's other less used tools (`sidebar_more.rs`).
                    .child(sb.render_more_row(palette))
                    // In select mode the places can't be picked: they step back (`sidebar_select.rs`).
                    .when(selecting, |places| places.opacity(0.4)),
            )
            .children(self.render_select_head(sb, palette, cx))
            .children(self.render_filter_field(sb, palette, cx))
            .child(
                v_flex()
                    .id("sidebar-groups")
                    .debug_selector(|| "sidebar-groups".into())
                    .track_scroll(&sb.filter.scroll)
                    // A dragged session near the list's edge scrolls it (`session_drag_edge.rs`).
                    .on_drag_move(
                        sb.on(|sb, event: &DragMoveEvent<super::session_drag::SessionDrag>, _, cx| {
                            sb.drag_near_edge(event.event.position, event.bounds, cx);
                        }),
                    )
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .mt(px(6.))
                    // Always 1px, clear at rest, so the list does not jump when the line shows.
                    .border_t_1()
                    .border_color(if scrolled { palette.border } else { transparent_black() })
                    .px(px(8.))
                    .pb(px(8.))
                    // Its moving marks are drawn over the sidebar, not in this list (`sidebar_marks.rs`).
                    .children(sb.marks.clone().collect(|| {
                        let mut groups = Vec::new();
                        // The sidebar's order: the sections, then one group per project. The chats in no project
                        // and the sessions in the empty workspace are in the default section (`session_sections.rs`).
                        groups.push(self.render_projects(sb, palette, window, cx).into_any_element());
                        // The sessions put aside close the projects they come from (`sidebar_history.rs`). Servers
                        // have no section here: Settings › Servers and Add a project manage them.
                        if !self.filtering(sb) {
                            groups.push(self.render_history(sb, palette, window, cx).into_any_element());
                        }
                        groups.extend(
                            self.render_message_hits(sb, palette, cx)
                                .map(IntoElement::into_any_element),
                        );
                        if self.account_gateway().is_some() {
                            groups.extend(self.render_following(palette, cx).map(IntoElement::into_any_element));
                            groups.extend(
                                self.render_team_presence(palette, cx)
                                    .map(IntoElement::into_any_element),
                            );
                        }
                        groups
                    })),
            )
            .children(self.render_bulk_bar(sb, palette, cx))
            .children(
                self.account_gateway()
                    .is_some()
                    .then(|| self.render_cloud_strip(palette, cx))
                    .flatten(),
            )
            // In select mode the bar takes the footer's place: the status cards step out, as the places step back, so
            // no card of another radius and fill stacks under the bar (`sidebar_select.rs`). Errors (the cloud strip)
            // stay.
            .children(
                (!selecting && self.account_gateway().is_some())
                    .then(|| self.render_sidebar_budget(palette, cx))
                    .flatten(),
            )
            .children(
                (!selecting && self.account_gateway().is_some())
                    .then(|| self.render_setup_checklist(palette, cx))
                    .flatten(),
            )
            .children((!selecting).then(|| self.render_sidebar_awake(palette, cx)).flatten())
            .child(self.render_person(palette, cx))
            // The pointer on the card holds the session rows (`sidebar_hold.rs`).
            .relative()
            .child(sb.hold.watch(sb.this.clone()))
            .into_any_element()
    }

    /// The organization's name as the switcher shows it ("Personal" for the person's own account) and its mark: the
    /// logo, the person's icon, or the initials. The sidebar's switcher and the panel's pill both show them.
    pub(super) fn org_mark(&self, palette: Palette, cx: &App) -> (SharedString, AnyElement) {
        let name: SharedString = self
            .org_scope
            .account(cx)
            .map(|account| account.org_name.clone().into())
            .unwrap_or_else(|| "Nexus".into());
        let logo = self.org_scope.account(cx).and_then(|account| account.org_logo.clone());
        let personal = self.org_scope.account(cx).is_some_and(|account| account.personal);
        let name: SharedString = if personal { tr("Personal") } else { name };
        let mark = match logo {
            None if personal => glyph(Lucide::User, palette.icon).size(px(16.)).into_any_element(),
            Some(url) => super::logo::logo(url, 22.)
                .rounded(px(6.))
                .bg(white())
                // White on the light sidebar vanishes: a soft ring (a shadow, not a border) holds the tile's edge.
                .when(!palette.dark, |tile| {
                    tile.shadow(vec![BoxShadow {
                        color: gpui_kit::black().opacity(0.08),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(0.),
                        spread_radius: px(1.),
                        inset: false,
                    }])
                })
                .into_any_element(),
            None => div()
                .size(px(16.))
                .flex_none()
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.selected)
                .text_size(px(8.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(initials(&name))
                .into_any_element(),
        };
        (name, mark)
    }

    /// The organization's switcher (`OrgSwitcher` in Nexus UI's `shell.tsx`). With a logo it shows it, the name and
    /// "by NEXUS" under it (`OrgBrand`); without one, the initials. A build without the wordmark (`WORDMARK_HELD`) shows
    /// the name alone.
    fn render_org(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let (name, mark) = self.org_mark(palette, cx);
        let has_logo = self
            .org_scope
            .account(cx)
            .is_some_and(|account| account.org_logo.is_some());
        let label = if has_logo && !crate::assets::WORDMARK_HELD {
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .line_height(relative(1.2))
                .child(div().truncate().child(name))
                .child(
                    h_flex()
                        .gap(px(3.))
                        .text_size(px(10.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(palette.muted)
                        .child("by")
                        .child(
                            svg()
                                .path(crate::assets::WORDMARK)
                                .w(px(40.))
                                .h(px(7.))
                                .text_color(palette.muted),
                        ),
                )
                .into_any_element()
        } else {
            div().flex_1().min_w(px(0.)).truncate().child(name).into_any_element()
        };
        if self.account_gateway().is_none() {
            return h_flex()
                .h(px(46.))
                .px(px(16.))
                .gap(px(8.))
                .child(mark)
                .child(label)
                .into_any_element();
        }
        h_flex()
            .relative()
            .pt(px(4.))
            .px(px(8.))
            .pb(px(6.))
            .gap(px(4.))
            .child(
                h_flex()
                    .id("org")
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(36.))
                    .px(px(8.))
                    .gap(px(8.))
                    .rounded(px(crate::tokens::radius::CONTROL))
                    .text_size(px(ROW_TEXT))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .when(self.overlay.org_menu().is_some(), |row| row.bg(palette.hover))
                    .hover(|style| style.bg(palette.hover))
                    .menu_trigger(
                        self.overlay.org_menu().is_some(),
                        cx,
                        |this| this.overlay.org_menu().is_some(),
                        |this, _, cx| this.toggle_org_menu(cx),
                    )
                    .child(mark)
                    .child(label)
                    .child(glyph(Lucide::ChevronsUpDown, palette.icon).size(px(14.))),
            )
            // Search is in the window head now, beside the sidebar toggle (`render_title_bar`).
            .children(self.render_org_menu(8., 42., palette, cx))
            .into_any_element()
    }

    /// The sessions in the empty workspace (a session with no project) the sidebar lists, in the default section unless
    /// the person moved them: all but the snoozed and settled ones (the one on screen stays).
    pub(super) fn loose_sessions(&self) -> Vec<&code::CodeSession> {
        let now = code::now_ms();
        self.projects
            .iter()
            .filter(|project| project.empty_workspace)
            .flat_map(|project| project.sessions.iter())
            .filter(|session| {
                let open = matches!(&self.view, View::Code(open) if open.id == session.id);
                session.shown_aside(now, open).is_none()
            })
            .collect()
    }

    /// Code projects and their sessions (`WorkbenchSidebar`).
    /// A project row folds its sessions and shows session and menu actions on hover.
    fn render_projects(
        &self,
        sb: &Sidebar,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let now_ms = code::now_ms();
        let filtering = self.filtering(sb);
        let listed: Vec<(&code::CodeProject, Vec<&code::CodeSession>)> = if filtering {
            // A search finds snoozed and settled sessions in place, and folds nothing. The sessions with no folder it
            // found go to the default section with the empty workspace's.
            let (loose, mut listed) = self.filter_kept_sessions(sb);
            if let Some(empty) = self.projects.iter().find(|project| project.empty_workspace)
                && !loose.is_empty()
            {
                listed.push((empty, loose));
            }
            listed
        } else {
            // A cloud session stays in its repository's project whatever its machine does: asleep, it keeps the rows
            // last read from its machine, with a moon on each (`cloud_session_mark`). The empty workspace's sessions
            // go to the default section (`session_sections::split`).
            self.projects
                .iter()
                .map(|project| {
                    // The open session stays in its project while it is on screen, as the Nexus app keeps it, unless it
                    // is settled: that one stays under "Settled" (`CodeSession::shown_aside`).
                    let active = project
                        .sessions
                        .iter()
                        .filter(|session| {
                            let open = matches!(&self.view, View::Code(open) if open.id == session.id);
                            session.shown_aside(now_ms, open).is_none()
                        })
                        .collect();
                    (project, active)
                })
                .collect()
        };
        // The sessions the person moved into a section show there, over the projects, and leave their projects' lists
        // and counts (`session_sections.rs`). A search drops a project whose found sessions all went to a section.
        let found_empty: std::collections::HashSet<&str> = listed
            .iter()
            .filter(|(_, sessions)| sessions.is_empty())
            .map(|(project, _)| project.id.as_str())
            .collect();
        let (filed, mut listed) = super::session_sections::split(&self.groups.groups, listed);
        if filtering {
            listed.retain(|(project, sessions)| !sessions.is_empty() || found_empty.contains(project.id.as_str()));
        }
        // The chats in no project are in the default section too, where Recents listed them.
        let chat_rows = self.chat_sessions.rows(cx);
        let chats: Vec<&crate::model::SessionSummary> = if self.account_gateway().is_none() {
            Vec::new()
        } else if filtering && !self.project_filter_open(sb) {
            self.filter_kept(sb, &chat_rows).chats
        } else if filtering {
            Vec::new()
        } else {
            chat_rows
                .iter()
                .filter(|session| self.chat_project(&session.id).is_none())
                .collect()
        };
        let nothing_found =
            listed.is_empty() && chats.is_empty() && filed.iter().all(|filed| filed.sessions.is_empty());
        // Until the first read lands, the sections wait with the projects under one skeleton (`sidebar_loading`), so
        // nothing shows empty and then fills, or pushes the rows below it down.
        if !filtering && self.sidebar_loading(cx) {
            return v_flex().child(self.render_project_groups(
                sb,
                Vec::new(),
                false,
                false,
                now_ms,
                palette,
                window,
                cx,
            ));
        }
        let sections = self.render_sections(sb, filed, chats, filtering, now_ms, palette, window, cx);
        let group = self.render_project_groups(sb, listed, filtering, nothing_found, now_ms, palette, window, cx);
        // The sections sit over the projects (board S1).
        v_flex().children(sections).child(group)
    }

    /// The sidebar's lists wait for their first read: this computer's projects and sessions (`refresh_code_overview`),
    /// and in Gateway mode the project list (saved or read). Until both are in, the sections and projects show one
    /// skeleton, and then arrive together, as the folders did. An error ends the wait: the overview read answers it. With
    /// no store open yet (no organization known, offline) nothing is read, so nothing is waited for.
    pub(super) fn sidebar_loading(&self, cx: &App) -> bool {
        (self.code_scope.is_some() && !self.code_list.loaded) || self.org_scope.projects_mode.read(cx).loading()
    }

    /// The projects' group under the sections: its head, then each project with the sessions `listed` left it.
    #[allow(clippy::too_many_arguments)]
    fn render_project_groups(
        &self,
        sb: &Sidebar,
        listed: Vec<(&code::CodeProject, Vec<&code::CodeSession>)>,
        filtering: bool,
        nothing_found: bool,
        now_ms: i64,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let chat_rows = self.chat_sessions.rows(cx);
        let group = v_flex().child(
            h_flex()
                .group("projects-head")
                .h(px(28.))
                .mt(px(16.))
                .pl(px(8.))
                .pr(px(2.))
                .text_xs()
                .text_color(palette.faint)
                .gap(px(4.))
                .child(self.render_project_filter_input(sb, palette, cx))
                // Local mode's ⋯ (Import), left of the + so the + keeps its place (`sidebar_groups.rs`).
                .children(self.render_local_projects_more(palette, cx))
                .child(self.render_add_project(palette, cx)),
        );
        // Gateway mode: the saved list while the Gateway can't be reached says so, and skeleton rows wait for the first.
        let group = group.children(super::gateway_rows::offline_line(
            self.org_scope.projects_mode.read(cx),
            palette,
        ));
        if self.sidebar_loading(cx) && !self.filtering(sb) {
            return group.child(super::gateway_rows::loading(palette));
        }
        if let Some(error) = self.code_list.error.clone() {
            return group.child(note(error, palette.faint)).child(
                Button::new("sidebar-code-retry")
                    .ghost()
                    .label(tr("Retry"))
                    .on_click(cx.listener(|this, _, window, cx| this.retry_code_store(window, cx))),
            );
        }
        // One list: where a project runs is its icon, not a group (this computer, a server, or the cloud).
        let new_field = self.render_new_project_field(false, palette);
        // Cloud sessions on a repository with no project here: a cloud project each, after the others.
        let cloud: Vec<AnyElement> = if self.filtering(sb) {
            Vec::new()
        } else {
            self.render_cloud_projects(sb, palette, cx)
        };
        // The empty workspace is no project: its sessions are in the default section.
        let no_projects = self.projects.iter().all(|project| project.empty_workspace);
        if no_projects
            && self.groups.groups.projects.is_empty()
            && new_field.is_none()
            && self.gateway_view(cx).is_none_or(|gateway| gateway.shown().is_empty())
        {
            if !cloud.is_empty() {
                return group.children(cloud);
            }
            return group
                .children(self.account_gateway().is_some().then(|| {
                    place_row("new-project", Lucide::FolderPlus, tr("New project"), false, palette)
                        .on_click(cx.listener(|this, _, window, cx| this.open_new_project(window, cx)))
                }))
                .child(
                    place_row("open-folder", Lucide::FolderOpen, tr("Open a folder"), false, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.add_project(cx))),
                );
        }
        let group = group.children(new_field);
        if filtering && nothing_found {
            return group
                .child(note(tr("No projects or sessions found"), palette.muted))
                .child(note(tr("Try another name or branch."), palette.faint))
                .child(
                    Button::new("clear-project-search-empty")
                        .ghost()
                        .label(tr("Clear search"))
                        .on_click(cx.listener(|this, _, window, cx| this.clear_filter(window, cx))),
                );
        }
        // Gateway mode: each Gateway project is a group first, its folders and cloud sessions in it; the rest stays under
        // "On this computer" (`gateway_groups.rs`). Local mode has no Gateway groups.
        let gateway_view = self.gateway_view(cx);
        let gateway_mode = gateway_view.is_some();
        let leads = gateway_view.as_ref().map(|gateway| gateway.leads()).unwrap_or_default();
        let (gateway_entries, listed) = if let Some(gateway) = &gateway_view {
            let (groups, rest) = gateway.groups(&leads, listed);
            let entries: Vec<_> = groups
                .into_iter()
                .filter(|group| !filtering || !group.sessions.is_empty())
                .map(super::project_list::Entry::Code)
                .collect();
            let entries = if filtering {
                entries
            } else {
                super::project_list::arrange(entries, &gateway.project_order())
            };
            (entries, rest)
        } else {
            (Vec::new(), listed)
        };
        // One repository is one project, wherever its copies run (`repo_groups.rs`). The person's own projects join
        // them in one list: pinned Code projects first, then each by when it was added (`project_list.rs`).
        let plain: &[crate::project_groups::PlainProject] = if filtering { &[] } else { &self.groups.groups.projects };
        let merged = super::project_list::merge(super::repo_groups::group(listed), plain);
        // The order the person dragged them in; a search lists them as found, and moves none (`project_drag.rs`).
        let merged = if filtering {
            merged
        } else {
            super::project_list::arrange(merged, self.groups.groups.project_order())
        };
        // Every build drags projects. A search turns dragging off: its partial list can't give a whole order.
        // Gateway projects move among themselves, and this computer's among theirs.
        let draggable = !filtering;
        let gateway_keys: Option<std::rc::Rc<[String]>> =
            draggable.then(|| gateway_entries.iter().map(|entry| entry.key()).collect());
        let keys: Option<std::rc::Rc<[String]>> = draggable.then(|| merged.iter().map(|entry| entry.key()).collect());
        let local_head = (gateway_mode && !merged.is_empty()).then_some(gateway_entries.len());
        let entries = gateway_entries
            .into_iter()
            .map(|entry| (entry, gateway_keys.clone()))
            .chain(merged.into_iter().map(|entry| (entry, keys.clone())));
        let projects = entries.map(|(entry, keys)| {
            let slot = keys.map(|listed| super::project_drag::ProjectSlot {
                key: entry.key(),
                pinned: entry.pinned(),
                listed,
            });
            let repo = match entry {
                super::project_list::Entry::Plain(project) => {
                    return self.render_plain_project(sb, project, slot, now_ms, palette, cx);
                }
                super::project_list::Entry::Code(repo) => repo,
            };
            let ids = repo.ids();
            let places = repo.machines();
            let connected_on = |machine: Option<&str>| {
                machine.is_none_or(|id| {
                    self.servers.iter().any(|server| {
                        server.id == id && matches!(server.status, nexus_remote::machine::Status::Connected { .. })
                    }) || self.cloud_machines.iter().any(|machine| {
                        machine.id == id && matches!(machine.status, nexus_remote::machine::Status::Connected { .. })
                    })
                })
            };
            // Its "+" opens on a copy that answers: the lead's, else another's.
            let ready = repo
                .members
                .iter()
                .find(|member| connected_on(member.machine.as_deref()))
                .map(|member| member.id.clone());
            let project = repo.lead;
            let gateway = repo.gateway;
            // A Gateway group's folders, as its first quiet rows (`gateway_groups.rs`).
            let folders = if gateway && !filtering {
                self.gateway_view(cx)
                    .map(|view| view.linked_folders(&repo))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            // The order the person dragged them in; a search lists them as found. A Gateway group never moved here takes
            // its folder's order.
            let active = if filtering {
                repo.sessions
            } else if gateway {
                let order = self
                    .gateway_view(cx)
                    .map(|view| view.session_order(&repo))
                    .unwrap_or_default();
                super::session_order::arrange(repo.sessions, &order)
            } else {
                super::session_order::arrange(repo.sessions, self.groups.groups.session_order(&project.id))
            };
            // Rows do not move under the pointer, and glide when they move (`sidebar_hold.rs`). The count stays live.
            let live = active.len();
            let moment = cx.background_executor().now();
            let active = if filtering {
                active
            } else {
                self.hold_sessions(sb, &project.id, active, cx)
            };
            // The order on screen, for a drop that moves one of them; a search's partial list moves none.
            let listed: Option<std::rc::Rc<[String]>> =
                (!filtering).then(|| active.iter().map(|session| session.id.clone()).collect());
            let place = super::session_drag::Place::Project(project.id.clone());
            let members: std::rc::Rc<[String]> = ids.clone().into();
            let project_target = || super::session_drag::Target::Project {
                lead: project.id.clone(),
                members: members.clone(),
            };
            let folded = !filtering && sb.folded_projects.contains(&project.id);
            let filed: Vec<_> = if filtering {
                Vec::new()
            } else {
                ids.iter()
                    .flat_map(|id| self.chats_in(&crate::project_groups::Home::Code(id.clone()), &chat_rows))
                    .collect()
            };
            // Cloud sessions on this repository whose machine was not read yet: their rows file here too.
            let waiting: Vec<&crate::machines::CloudView> = if filtering {
                Vec::new()
            } else if gateway {
                // Every repository of the Gateway project.
                project
                    .remotes
                    .iter()
                    .filter_map(|remote| super::repo_groups::repo_key(std::slice::from_ref(remote)))
                    .flat_map(|key| self.unread_cloud_machines_in(Some(&key), cx))
                    .collect()
            } else {
                super::repo_groups::repo_key(&project.remotes)
                    .map(|key| self.unread_cloud_machines_in(Some(&key), cx))
                    .unwrap_or_default()
            };
            let total = live + filed.len() + waiting.len();
            let menu_open = self.overlay.project_menu().map(String::as_str) == Some(project.id.as_str());
            let reveal = sb.project_hover_motion.get(&project.id).copied().unwrap_or_default();
            let expansion = if filtering {
                super::folder_motion::Transition::settled(1.)
            } else {
                sb.project_fold_motion
                    .get(&project.id)
                    .copied()
                    .unwrap_or_else(|| super::folder_motion::Transition::settled(if folded { 0. } else { 1. }))
            };
            let id = project.id.clone();
            // A folded project hides its sessions' marks: its head shows the loudest, so work and a wait stay in sight.
            let hidden_state = folded
                .then(|| loudest(active.iter().map(|session| self.session_mark(session, cx))))
                .flatten();
            // A Gateway project's "+" starts in a folder or copy that answers, else in the cloud on its first repository.
            // Offline it is off: the session would not reach the project's cloud.
            let gateway_plus = gateway.then(|| {
                let lead = project.clone();
                let here = ready.as_ref().is_some_and(|id| {
                    repo.members
                        .iter()
                        .any(|member| &member.id == id && member.machine.is_none())
                });
                let off = self.projects_offline(cx) || (ready.is_none() && project.remotes.is_empty());
                let tip: SharedString = if here {
                    tr("New session in {project}, on this computer")
                } else {
                    tr("New session in {project}, in the cloud")
                }
                .replace("{project}", &project.name)
                .into();
                let button = small_button(
                    SharedString::from(format!("project-new-{}", project.id)),
                    Lucide::Plus,
                    palette,
                );
                if off {
                    button
                        .opacity(0.4)
                        .cursor_default()
                        .on_click(|_, _, cx| cx.stop_propagation())
                } else {
                    let ready = ready.clone();
                    button
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.groups.section_pending = None;
                            this.open_new_in_gateway(&lead, ready.clone(), window, cx);
                        }))
                }
            });
            let ready = if gateway { None } else { ready };
            let action_width = if ready.is_some() || gateway_plus.is_some() {
                46.
            } else {
                22.
            };
            let actions = h_flex()
                .w(px(action_width))
                .h(px(ROW))
                .flex_none()
                .items_center()
                .gap(px(2.))
                .children(gateway_plus)
                .when_some(ready, |actions, id| {
                    actions.child({
                        let tip: SharedString = tr("New session in {project}")
                            .replace("{project}", &project.name)
                            .into();
                        small_button(
                            SharedString::from(format!("project-new-{}", project.id)),
                            Lucide::Plus,
                            palette,
                        )
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            // A project's "+" files nothing in a section, even with New session open from one's.
                            this.groups.section_pending = None;
                            this.open_new_code_in(id.clone(), window, cx);
                        }))
                    })
                })
                .child({
                    let id = project.id.clone();
                    small_button(
                        SharedString::from(format!("project-more-{}", project.id)),
                        Lucide::Ellipsis,
                        palette,
                    )
                    .menu_trigger(
                        self.overlay.project_menu().map(String::as_str) == Some(id.as_str()),
                        cx,
                        {
                            let id = id.clone();
                            move |this| this.overlay.project_menu().map(String::as_str) == Some(id.as_str())
                        },
                        {
                            let members = members.clone();
                            move |this, _, cx| this.toggle_project_menu(&id, &members, cx)
                        },
                    )
                });
            let head = h_flex()
                .id(SharedString::from(format!("project-{}", project.id)))
                .debug_selector(|| format!("project-{}", project.id))
                .on_hover({
                    let id = project.id.clone();
                    sb.on(move |sb, hovered: &bool, _, cx| {
                        sb.project_hover_motion
                            .entry(id.clone())
                            .or_default()
                            .retarget(if *hovered { 1. } else { 0. }, motion::UI);
                        cx.notify();
                    })
                })
                .relative()
                .h(px(ROW))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(crate::tokens::radius::CONTROL))
                .text_size(px(ROW_TEXT))
                .text_color(palette.secondary)
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
                // A project just made or imported is the one picked, until the next click on the sidebar.
                .when(
                    self.org_scope.projects_mode.read(cx).made() == Some(project.id.as_str()),
                    |row| row.bg(palette.selected).text_color(palette.foreground),
                )
                .on_click(sb.on(move |sb, _, _, cx| {
                    cx.emit(SidebarEvent::ProjectHeadClicked);
                    let folded = sb.folded_projects.contains(&id);
                    sb.fold_project(&id, !folded, cx);
                }))
                .on_mouse_down(MouseButton::Right, {
                    let id = project.id.clone();
                    let members = members.clone();
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_overlay(Overlay::ProjectMenu(id.clone()));
                        this.claude_trust.memory.page = false;
                        this.set_project_delete(None, cx);
                        this.read_project_menu_trust(&members, cx);
                        this.read_project_menu_memory(&members, cx);
                    })
                })
                // The actions slide in on hover, so a press can land where "+" is going before its hitbox is there.
                // This fixed zone, painted under them, keeps that press from folding the project instead.
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(px(8.))
                        .w(px(action_width))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                )
                // A project just made or added scrolls the list to its head (`sidebar_reveal.rs`).
                .children(sb.reveal.marker(
                    |key| key == project.id || members.iter().any(|member| member == key),
                    &sb.filter.scroll,
                ))
                // A Gateway project is a folder wherever its copies run: where a session runs is its own tag.
                .child(if gateway {
                    glyph(Lucide::Folder, palette.icon).into_any_element()
                } else {
                    self.project_place_icon(&places, folded, palette)
                })
                // The name, or the field that renames it (Gateway and Code projects alike).
                .child(super::gateway_rows::name(
                    project,
                    self.org_scope.project_ui.renaming.as_ref(),
                ))
                // The project's cloud status chip (`projects_mode.rs`); nothing while projects are off.
                .children(projects_mode::status_slot(self.project_link(&project.id, cx), palette))
                // Status and count keep their place in the row while the actions make room on their right.
                .when_some(hidden_state, |row, state| {
                    row.child(status_mark(&format!("project-{}", project.id), state, palette))
                })
                .when(project.pinned, |row| row.child(glyph(Lucide::Pin, palette.faint)))
                // A project with no sessions has no count, and no empty space for one next to the actions.
                .when(total > 0, |row| {
                    let selector = format!("project-count-{}", project.id);
                    row.child(
                        div()
                            .debug_selector(move || selector.clone())
                            .min_w(px(16.))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .child(hint(total.to_string(), palette)),
                    )
                })
                .child({
                    let frame = div().flex_none().overflow_hidden().child(actions);
                    let reveal = if menu_open {
                        super::folder_motion::Transition::settled(1.)
                    } else {
                        reveal
                    };
                    reveal.draw(frame, format!("project-actions-{}", project.id), move |frame, value| {
                        // Cancel the row gap when closed, so the count rests at the original right edge.
                        frame
                            .w(px(action_width * value))
                            .ml(px(-8. * (1. - value)))
                            .opacity(value)
                    })
                })
                .when(menu_open, |head| {
                    if gateway {
                        head.child(self.render_gateway_menu(project, palette, cx))
                    } else {
                        head.child(self.render_project_actions(
                            project,
                            &ids,
                            sb.project_delete.as_deref() == Some(project.id.as_str()),
                            palette,
                            window,
                            cx,
                        ))
                    }
                });
            // Linked sessions hang under the session that started them (`session-tree.ts`). Five top rows show, each
            // with its linked ones, then "Show N more"; one that needs the person, runs, is open or is pinned always shows.
            let full_tree = super::session_tree::tree(&active);
            let expanded = sb.project_show_all.contains(&project.id);
            let (shown, hidden) = self.shown_in_list(&full_tree, filtering || expanded, cx);
            let tree = super::sidebar_sections::keep_shown(&full_tree, &shown);
            // A parent's caret folds its subsessions (`session_tree::drawn`); a filter shows every match. A parent
            // still folding keeps them in sight until its motion ends.
            let folds = if filtering {
                std::collections::HashSet::new()
            } else {
                sb.parents_out_of_sight()
            };
            let (tree, summaries) = super::session_tree::drawn(&tree, &folds);
            let unfolded = |id: &str| if filtering { 1. } else { sb.parent_unfolded(id) };
            let at: Vec<(&str, usize)> = tree
                .iter()
                .map(|(session, depth)| (session.id.as_str(), *depth))
                .collect();
            let openness = super::session_tree::openness(&at, unfolded);
            let folding = !filtering && sb.parents_moving();
            if folding {
                window.request_animation_frame();
            }
            let reduced = cx.reduce_motion();
            let gliding = sb.hold.moving(&project.id, moment);
            let (rows, waiting, chats) =
                super::sidebar_marks::in_place_while(expansion.moving() || gliding || folding, || {
                    let families = super::session_tree::families(&at);
                    let pinned: std::collections::HashMap<&str, bool> = active
                        .iter()
                        .map(|session| (session.id.as_str(), session.pinned))
                        .collect();
                    let rows: Vec<(AnyElement, usize, super::session_tree::Nested)> = tree
                        .iter()
                        .zip(&families)
                        .zip(&summaries)
                        .filter(|_| expansion.visible())
                        .map(|(((session, depth), (top, last)), family)| {
                            let row = self
                                .render_session_row_at(sb, session, *depth, *family, None, now_ms, palette, window, cx);
                            let open = super::sidebar_filter::Open::Code(session.id.clone());
                            let row = self.filter_cursor_mark(sb, row, &open, palette);
                            let slot = listed.clone().map(|listed| super::session_drag::RowSlot {
                                project: project.id.clone(),
                                section: None,
                                members: members.clone(),
                                listed,
                                top: top.to_string(),
                                last: last.to_string(),
                                pinned: pinned.get(top).copied().unwrap_or(session.pinned),
                            });
                            let row = self.drag_row(sb, row, session, place.clone(), *depth, slot, palette, cx);
                            let row = sb.hold.draw(&project.id, &session.id, row, moment, window);
                            let nested = super::session_tree::Nested {
                                height: sb.row_exits.height(
                                    [(session.id.as_str(), super::session_tree::row_height(session))],
                                    std::time::Instant::now(),
                                    reduced,
                                ),
                                unfolded: unfolded(&session.id),
                            };
                            (row, *depth, nested)
                        })
                        .collect();
                    let rows = super::session_tree::nest(rows, palette);
                    let waiting: Vec<AnyElement> = if expansion.visible() && gateway {
                        // A Gateway group's cloud sessions load on their own: skeleton rows, or one line with Retry.
                        self.render_waiting_gateway(&project.id, waiting, palette, cx)
                    } else if expansion.visible() {
                        waiting
                            .into_iter()
                            .map(|machine| self.cloud_row(machine, 24., palette, cx).into_any_element())
                            .collect()
                    } else {
                        Vec::new()
                    };
                    // A project's chats file under its sessions, and fold with them.
                    let chats: Vec<AnyElement> = if expansion.visible() {
                        filed
                            .iter()
                            .map(|chat| self.render_filed_chat(sb, chat, now_ms, palette, cx))
                            .collect()
                    } else {
                        Vec::new()
                    };
                    (rows, waiting, chats)
                });
            let show_more = (hidden > 0 && expansion.visible()).then(|| {
                let project_id = project.id.clone();
                super::sidebar_sections::show_more_link(format!("project-show-more-{}", project_id), palette)
                    .on_click(sb.on(move |sb, _, _, cx| {
                        sb.project_show_all.insert(project_id.clone());
                        sb.save_folds();
                        cx.notify();
                    }))
                    .child(div().underline().child(super::sessions_list::show_more_label(hidden)))
            });
            let empty = total == 0 && !filtering;
            // Only the rows the limit shows count, so a folding project with "Show N more" folds from its real height.
            // A row under a folding parent counts as far as it shows (`session_tree::openness`).
            let sessions_height = sb.row_exits.height(
                tree.iter()
                    .zip(&openness)
                    .map(|((session, _), open)| (session.id.as_str(), super::session_tree::row_height(session) * open)),
                std::time::Instant::now(),
                cx.reduce_motion(),
            ) - sb.hold.shortfall(&project.id, moment);
            let height = folders.len() as f32 * ROW
                + if empty {
                    ROW
                } else {
                    (filed.len() + waiting.len() + usize::from(hidden > 0)) as f32 * ROW + sessions_height
                };
            let folders: Vec<AnyElement> = folders
                .into_iter()
                .map(|(local, path)| super::gateway_rows::linked_folder(&local, path, palette))
                .collect();
            // Under its sessions, the project's foot takes a session dropped there, as its head does.
            let foot = v_flex()
                .flex_none()
                .children(show_more)
                .children(waiting)
                .children(chats)
                .when(empty, |column| {
                    column.child(
                        div()
                            .pl(px(SESSION_INDENT - 8.))
                            .child(note(tr("No sessions yet. + starts one here."), palette.faint)),
                    )
                });
            let foot = self.drop_zone(
                sb,
                foot.into_any_element(),
                format!("project-foot-{}", project.id),
                project_target(),
                palette,
                cx,
            );
            let contents = v_flex().flex_none().children(folders).children(rows).child(foot);
            let sessions = expansion.draw(
                div().flex_none().child(contents),
                format!("project-sessions-{}", project.id),
                move |frame, value| {
                    frame
                        .h(px(height * value))
                        .opacity(value)
                        .when(value < 1., |frame| frame.overflow_hidden())
                },
            );
            // A session put aside or archived comes back when dropped on its own project.
            let head = self.drop_zone(
                sb,
                head.into_any_element(),
                format!("project-head-{}", project.id),
                project_target(),
                palette,
                cx,
            );
            // A Gateway project's write that was refused: one line under its head, outside the fold.
            // A refused rename, else a made project's steps that did not save, with Retry.
            let error = super::gateway_groups::gateway_id(&project.id)
                .filter(|_| gateway)
                .and_then(|id| Some((id, self.org_scope.projects_mode.read(cx).error_of(id)?)))
                .map(|(id, error)| {
                    let (lead, name) = (project.id.clone(), project.name.clone());
                    let on_rename = cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.begin_project_rename(&lead, &name, window, cx)
                    });
                    super::gateway_rows::error_line(id, error, on_rename, palette)
                })
                .or_else(|| self.render_gap_line(project, gateway, palette, cx));
            // Each project is a group: its header 32px high, its sessions right under it. Groups stack like rows, open
            // or folded: opening a project adds its sessions and no space around them.
            // The head lifts the project, and the whole block takes a project dropped on it (`project_drag.rs`).
            let Some(slot) = slot else {
                return v_flex().child(head).children(error).child(sessions).into_any_element();
            };
            let head = self.project_drag_source(head, &slot, &project.name, palette, cx);
            let block = v_flex().child(head).children(error).child(sessions).into_any_element();
            self.project_drop_target(sb, block, slot, palette, cx)
        });
        let mut projects: Vec<AnyElement> = projects.collect();
        // Gateway mode: this computer's projects that match no Gateway project come after a head of their own.
        if let Some(at) = local_head {
            projects.insert(at, self.render_local_head(palette, cx));
        }
        // Local mode: the import offer at the foot, under every row (`sidebar_groups.rs`).
        let offer = if filtering {
            None
        } else {
            self.render_local_offer_foot(palette, cx)
        };
        group.children(projects).children(cloud).children(offer)
    }

    pub(super) fn toggle_project_menu(&mut self, id: &str, ids: &[String], cx: &mut Context<Self>) {
        self.org_scope.projects_mode.update(cx, |mode, _| mode.clear_errors());
        if self.overlay.project_menu().is_some_and(|open| open == id) {
            self.overlay.close_project_menu();
            cx.notify();
        } else {
            self.open_overlay(Overlay::ProjectMenu(id.to_string()));
            self.claude_trust.memory.page = false;
            self.set_project_delete(None, cx);
            self.read_project_menu_trust(ids, cx);
            self.read_project_menu_memory(ids, cx);
        }
    }

    /// The actions for a Code project. Under them, the project's cloud parts (`projects_mode.rs`).
    fn render_project_actions(
        &self,
        project: &code::CodeProject,
        ids: &[String],
        asking_delete: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (pin_icon, pin_label) = if project.pinned {
            (Lucide::PinOff, tr("Unpin project"))
        } else {
            (Lucide::Pin, tr("Pin project"))
        };
        let pin = {
            let (ids, pinned) = (ids.to_vec(), project.pinned);
            menu_row("project-pin", pin_icon, pin_label, palette).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                for id in &ids {
                    this.update_project(id.clone(), Some(!pinned), None, cx);
                }
            }))
        };
        // Rename edits the name in the row, as a Gateway project's Rename does (`sidebar_groups.rs`).
        let rename = {
            let (lead, members, name) = (project.id.clone(), ids.to_vec(), project.name.clone());
            menu_row("project-rename", Lucide::Pencil, tr("Rename"), palette)
                .debug_selector(|| "project-rename".into())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.begin_code_project_rename(&lead, members.clone(), &name, window, cx);
                }))
        };
        let archive = {
            let ids = ids.to_vec();
            menu_row("project-archive", Lucide::Archive, tr("Archive project"), palette)
                .debug_selector(|| "project-archive".into())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    for id in &ids {
                        this.update_project(id.clone(), None, Some(true), cx);
                    }
                }))
        };
        let delete = {
            let id = project.id.clone();
            menu_row("project-delete", Lucide::Trash, tr("Delete project"), palette)
                .debug_selector(|| "project-delete".into())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.ask_delete_project(&id, cx);
                }))
        };
        // New section comes first, over a line (board M4): a section is the person's, across projects.
        let new_section = menu_row("project-new-section", Lucide::ListPlus, tr("New section"), palette)
            .debug_selector(|| "project-new-section".into())
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.new_section(None, window, cx);
            }));
        let menu = menu_box(
            SharedString::from(format!("project-menu-{}", project.id)),
            240.,
            palette,
        )
        .text_size(px(ROW_TEXT))
        .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
            this.overlay.close_project_menu();
            cx.notify();
        }));
        let menu = if asking_delete {
            menu.child(self.render_project_delete(&project.name, ids, palette, cx))
        } else if self.claude_trust.memory.page {
            menu.child(self.render_project_memory_page(ids, palette, cx))
        } else {
            // New section, then actions on the project, then the agents' settings for it (Trust, Memory), cut by a line.
            let trust = self.render_project_trust(&project.id, ids, palette, window, cx);
            let memory = self.render_project_memory(ids, palette, cx);
            let settings = trust.is_some() || memory.is_some();
            menu.child(new_section)
                .child(super::code_dock::menu_divider(palette))
                .child(pin)
                .child(rename)
                .child(archive)
                .child(delete)
                .when(settings, |menu| {
                    menu.child(div().h(px(1.)).mx(px(4.)).my(px(3.)).bg(palette.menu_ring()))
                })
                .children(trust)
                .children(memory)
                .children(projects_mode::cloud_parts(self.project_link(&project.id, cx), palette))
        };
        div().absolute().right_0().top(px(ROW)).child(
            deferred(
                anchored()
                    .anchor(Anchor::TopRight)
                    .offset(point(px(0.), px(2.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        // Reserve the tallest page's height for window snapping (the Memory choices, each with its
                        // line; taller than New section's row and line over the actions). Late reads must leave
                        // Archive in place. A minimum, so the cloud parts under the actions still count toward the
                        // height.
                        div().min_h(px(8. * MENU_ROW_HEIGHT + 12.)).child(menu),
                    ),
            )
            .with_priority(1),
        )
    }

    /// Ask before deleting project `id`: its menu, or its archived row, shows the question in its place.
    pub(super) fn ask_delete_project(&mut self, id: &str, cx: &mut Context<Self>) {
        self.set_project_delete(Some(id.to_string()), cx);
    }

    /// The project Delete asks about, or None: kept on the sidebar, which draws the question.
    pub(super) fn set_project_delete(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.sidebar.edit(cx, |sidebar, cx| {
            sidebar.project_delete = id;
            cx.notify();
        });
        cx.notify();
    }

    /// The question, with Cancel and Delete. `ids` are the project's members, one per computer that has it.
    pub(super) fn render_project_delete(
        &self,
        name: &str,
        ids: &[String],
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cancel = menu_row("project-delete-cancel", Lucide::X, tr("Cancel"), palette)
            .debug_selector(|| "project-delete-cancel".into())
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.set_project_delete(None, cx);
            }));
        let delete = {
            let (name, ids) = (name.to_string(), ids.to_vec());
            menu_row("project-delete-confirm", Lucide::Trash, tr("Delete"), palette)
                .debug_selector(|| "project-delete-confirm".into())
                .text_color(palette.destructive)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.delete_project(name.clone(), ids.clone(), cx);
                }))
        };
        v_flex()
            .debug_selector(|| "project-delete".into())
            .child(
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .text_color(palette.foreground)
                    .child(tr(super::project_delete::QUESTION)),
            )
            .child(
                div()
                    .px(px(8.))
                    .pb(px(6.))
                    .text_color(palette.muted)
                    .child(tr(super::project_delete::WHAT_HAPPENS)),
            )
            .child(h_flex().gap(px(6.)).justify_end().child(cancel).child(delete))
    }

    /// Removes the project from each computer that has it, then says how that went.
    pub(super) fn delete_project(&mut self, name: String, ids: Vec<String>, cx: &mut Context<Self>) {
        self.set_project_delete(None, cx);
        self.overlay.close_project_menu();
        let mut answers = Vec::new();
        for id in &ids {
            match self.runs(id) {
                Some(runs) => answers.push(runs.call("wb_project_remove", serde_json::json!({ "projectId": id }))),
                None => {
                    self.refuse_read_only(cx);
                    cx.notify();
                    return;
                }
            }
        }
        cx.spawn(async move |this, cx| {
            let answers: Vec<_> = futures::future::join_all(answers)
                .await
                .into_iter()
                .map(|answer| answer.unwrap_or_else(|_| Err("The command's answer was lost.".to_string())))
                .collect();
            let shown = this.update(cx, |this, cx| {
                let removed = super::project_delete::removed(&ids, &answers);
                this.sidebar
                    .edit(cx, |sidebar, cx| sidebar.forget_projects(removed, cx));
                this.show_notice(
                    super::project_delete::answer_text(&name, &answers),
                    None,
                    super::row_exit::DELETED_STAY,
                    cx,
                );
                this.refresh_code(cx);
                cx.notify();
            });
            if let Err(error) = shown {
                eprintln!("nexus-desktop-gpui: the project delete's answer had no window: {error}");
            }
        })
        .detach();
        cx.notify();
    }

    /// Pin or archive a project through this build's runner; read-only while the Nexus app holds the sessions.
    pub(super) fn update_project(
        &mut self,
        id: String,
        pinned: Option<bool>,
        archived: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        self.overlay.close_project_menu();
        match self.runs(&id) {
            Some(runs) => runs.update_project(id, pinned, archived),
            None => self.refuse_read_only(cx),
        }
        cx.notify();
    }

    /// Rename a Code project and its copies (`ids`) through their runners; read-only while the Nexus app holds the
    /// sessions. The list shows the new name when the runners push it.
    pub(super) fn rename_code_project(&mut self, ids: &[String], name: &str, cx: &mut Context<Self>) {
        for id in ids {
            match self.runs(id) {
                Some(runs) => runs.rename_project(id.clone(), name.to_string()),
                None => self.refuse_read_only(cx),
            }
        }
        cx.notify();
    }

    /// The person at the foot (`PersonRow`): initials, name and the settings gear; the row opens the account menu.
    fn render_person(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let name: SharedString = self
            .org_scope
            .account(cx)
            .map(|account| account.name.clone().into())
            .unwrap_or_else(|| {
                if self.is_local() {
                    "Not signed in".into()
                } else {
                    "You".into()
                }
            });
        div()
            .relative()
            .px(px(8.))
            .pb(px(4.))
            .child(
                h_flex()
                    .h(px(44.))
                    .gap(px(4.))
                    .child(
                        h_flex()
                            .id("person")
                            .debug_selector(|| "person".into())
                            .flex_1()
                            .min_w(px(0.))
                            .h(px(36.))
                            .px(px(6.))
                            .gap(px(8.))
                            .rounded(px(crate::tokens::radius::CONTROL))
                            .cursor_pointer()
                            .when(self.overlay.person_menu(), |row| row.bg(palette.hover))
                            .hover(|style| style.bg(palette.hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_overlay(Overlay::PersonMenu);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .size(px(24.))
                                    .flex_none()
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(palette.selected)
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(initials(&name)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(ROW_TEXT))
                                    .child(name),
                            ),
                    )
                    .child(icon_button("settings", Lucide::Settings, palette).on_click(
                        cx.listener(|this, _, window, cx| this.open_settings(SettingsSection::Appearance, window, cx)),
                    )),
            )
            .when_some(
                motion::presence("person-menu", self.overlay.person_menu(), cx),
                |foot, phase| {
                    let menu = phase.menu("person-menu", 4., self.render_person_menu(palette, cx));
                    foot.child(
                        div().absolute().top_0().left(px(8.)).child(
                            deferred(
                                anchored()
                                    .anchor(Anchor::BottomLeft)
                                    .offset(point(px(0.), px(-4.)))
                                    .snap_to_window_with_margin(px(8.))
                                    .child(menu),
                            )
                            .with_priority(1),
                        ),
                    )
                },
            )
    }

    fn render_person_menu(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_local() {
            return v_flex()
                .id("local-account-menu")
                .occlude()
                .w(px(self.sidebar_width() - 16.))
                .p(px(4.))
                .rounded(px(14.))
                .bg(palette.pop)
                .border_1()
                .border_color(palette.border)
                .shadow_lg()
                .child(
                    menu_row("menu-sign-in", Lucide::LogIn, tr("Sign in"), palette)
                        .on_click(cx.listener(|this, _, window, cx| this.sign_in_from_local(window, cx))),
                )
                .into_any_element();
        }

        let email = self
            .org_scope
            .account(cx)
            .map(|account| account.email.clone())
            .unwrap_or_default();
        let theme = |choice: ThemeChoice, id: &'static str, label: SharedString| {
            let picked = self.theme == choice;
            div()
                .id(id)
                .flex_1()
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::tokens::radius::INLINE))
                .text_xs()
                .cursor_pointer()
                .when(picked, |segment| {
                    segment.bg(palette.raised).text_color(palette.foreground)
                })
                .when(!picked, |segment| {
                    segment
                        .text_color(palette.muted)
                        .hover(|style| style.text_color(palette.foreground))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_theme(choice, cx)))
                .child(label)
        };
        // `occlude`: the backdrop under the menu closes it on mouse down, so a press on a row must not reach it, or the
        // menu goes before the row's click lands.
        v_flex()
            .id("person-menu")
            .occlude()
            .w(px(self.sidebar_width() - 16.))
            .p(px(4.))
            .gap(px(1.))
            .rounded(px(crate::tokens::radius::CARD))
            .floating_ground(crate::tokens::radius::CARD, palette.pop, true, &palette)
            .border_1()
            .border_color(palette.border)
            .shadow_lg()
            .text_size(px(13.))
            .text_color(palette.foreground)
            .when(!email.is_empty(), |menu| {
                menu.child(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .text_xs()
                        .text_color(palette.faint)
                        .truncate()
                        .child(email),
                )
            })
            .child(
                menu_row("menu-settings", Lucide::Settings, tr("Settings"), palette).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.overlay.close_person_menu();
                        this.open_settings(SettingsSection::Appearance, window, cx)
                    },
                )),
            )
            // The web's account page, where Google, Apple and the email code connect: two clicks from the sidebar.
            .when(self.account_gateway().is_some(), |menu| {
                menu.child(
                    menu_row("menu-sign-in-methods", Lucide::KeyRound, tr("Sign-in methods"), palette)
                        .on_click(cx.listener(|this, _, _, cx| this.open_sign_in_methods(cx))),
                )
            })
            .child(
                menu_row("menu-docs", Lucide::BookOpen, tr("Docs"), palette)
                    .on_click(cx.listener(|this, _, _, cx| this.open_docs(String::new(), cx))),
            )
            .when(self.account_gateway().is_some(), |menu| {
                menu.child(
                    menu_row("menu-feedback", Lucide::MessageCircle, tr("Send feedback"), palette)
                        .debug_selector(|| "menu-feedback".into())
                        .on_click(cx.listener(|this, _, window, cx| this.open_feedback(window, cx))),
                )
            })
            .child(
                h_flex()
                    .my(px(4.))
                    .p(px(2.))
                    .gap(px(2.))
                    .rounded(px(crate::tokens::radius::CONTROL))
                    .bg(palette.selected)
                    .child(theme(ThemeChoice::System, "System", tr("System")))
                    .child(theme(ThemeChoice::Light, "Light", tr("Light")))
                    .child(theme(ThemeChoice::Dark, "Dark", tr("Dark"))),
            )
            .child(div().h(px(6.)))
            .child(
                menu_row("menu-onboarding", Lucide::Sparkles, tr("Set up Nexus"), palette).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.overlay.close_person_menu();
                        this.restart_onboarding(window, cx);
                    },
                )),
            )
            .child(
                menu_row("menu-sign-out", Lucide::LogOut, tr("Sign out"), palette).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.overlay.close_person_menu();
                        this.request_sign_out();
                        cx.notify();
                    },
                )),
            )
            .into_any_element()
    }
}

/// A place: an icon and a name, 32px high, filled when it is where the person is.
pub(super) fn place_row(
    id: &'static str,
    icon: Lucide,
    label: impl Into<SharedString>,
    selected: bool,
    palette: Palette,
) -> Stateful<Div> {
    place_row_with(id, glyph(icon, palette.icon).size(px(16.)), label, selected, palette)
}

/// The Assistant row's icon: the Nexus mark at the rows' 16 px, tinted as their Lucide icons are. It breathes and turns
/// slowly while an answer streams, and eases to rest when it ends (A21·c, A13). Under less motion it stands still.
fn assistant_mark(thinking: bool, palette: Palette) -> impl IntoElement {
    div()
        .size(px(16.))
        .flex_none()
        .child(motion::breathing_mark("assistant-row-mark", 16., palette.icon).breathing(thinking))
}

/// What ends the Assistant row (A21·c): "Paused" while the person paused it (A11·b), which wins because nothing runs;
/// else a filled dot and "Needs you" while a write waits for the person, else the count of Nexus's replies not seen
/// yet, else the ⌘J hint.
pub(super) fn assistant_state(row: crate::pages::agent::RowState, paused: bool, palette: Palette) -> AnyElement {
    if paused {
        return div()
            .flex_none()
            .text_size(px(11.5))
            .text_color(palette.muted)
            .child(tr("Paused"))
            .into_any_element();
    }
    match assistant_trailing(row) {
        Trailing::NeedsYou => h_flex()
            .flex_none()
            .gap(px(6.))
            .text_size(px(11.5))
            .text_color(palette.foreground)
            .child(div().size(px(6.)).flex_none().rounded_full().bg(palette.foreground))
            .child(tr("Needs you"))
            .into_any_element(),
        Trailing::Unread(unread) => count(unread as usize, palette).into_any_element(),
        Trailing::Hint => shortcut_hint(ASSISTANT_HINT, palette).into_any_element(),
    }
}

/// What ends the Assistant row, by its state: Needs you wins over the count, and the count over the hint.
#[derive(Debug, PartialEq)]
pub(super) enum Trailing {
    NeedsYou,
    Unread(u32),
    Hint,
}

pub(super) fn assistant_trailing(row: crate::pages::agent::RowState) -> Trailing {
    if row.needs_you {
        Trailing::NeedsYou
    } else if row.unread > 0 {
        Trailing::Unread(row.unread)
    } else {
        Trailing::Hint
    }
}

/// A place row with any 16px icon: the Assistant's is the Nexus mark, not a Lucide icon.
fn place_row_with(
    id: &'static str,
    icon: impl IntoElement,
    label: impl Into<SharedString>,
    selected: bool,
    palette: Palette,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    h_flex()
        .id(id)
        .debug_selector(|| id.into())
        .h(px(ROW))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .text_size(px(ROW_TEXT))
        .cursor_pointer()
        .relative()
        .when(selected, |row| row.bg(palette.selected).text_color(palette.foreground))
        // The fill fades under the pointer; a selected row is filled already.
        .when(!selected, |row| {
            row.child(crate::motion::hover_fill("hover", palette.hover, 8.))
        })
        // Hover is set on every row, selected or not: left off a selected row, it kept the last hover's bright text
        // once the row lost its selection.
        .hover(move |style| style.text_color(palette.foreground))
        .when(!selected, |row| row.text_color(palette.secondary))
        .active(|style| style.opacity(0.85))
        .child(icon)
        .child(div().flex_1().child(label))
}

/// A session row: a leading state mark (the Agents tab's side chats), its title and how long ago it moved. The sidebar's
/// rows pass no mark and no age: canon rows start with the title and end with the state ([`state_slot`]), which the
/// caller adds after the row's text. With `title_tooltip`, hovering
/// a cut title shows the whole of it; a Code session's row shows its card instead (`session_peek.rs`). `retitled`:
/// when the title last changed on screen, so the new one rises into place (`motion::retitle`).
#[allow(clippy::too_many_arguments)]
pub(super) fn thread_row(
    id: SharedString,
    title: SharedString,
    name: Option<&str>,
    age: Option<String>,
    status: Option<(&str, Status)>,
    selected: bool,
    picked: bool,
    title_tooltip: bool,
    retitled: Option<std::time::Instant>,
    palette: Palette,
) -> Stateful<Div> {
    let mark = status.map(|(id, status)| status_mark(id, status, palette));
    thread_row_marked(
        id,
        title,
        name,
        age,
        mark,
        selected,
        picked,
        title_tooltip,
        retitled,
        palette,
    )
}

/// [`thread_row`] with its leading mark (if any) drawn by the caller.
#[allow(clippy::too_many_arguments)]
pub(super) fn thread_row_marked(
    id: SharedString,
    title: SharedString,
    name: Option<&str>,
    age: Option<String>,
    mark: Option<AnyElement>,
    selected: bool,
    picked: bool,
    title_tooltip: bool,
    retitled: Option<std::time::Instant>,
    palette: Palette,
) -> Stateful<Div> {
    // A picked row (bulk selection) is filled in the primary tone, hovered or not.
    let fill = if picked {
        Some(super::sidebar_select::picked_fill(palette))
    } else if selected {
        Some(palette.selected)
    } else {
        None
    };
    let selected = selected || picked;
    // Tests find the title by its row's id.
    let selector = format!("{id}-title");
    h_flex()
        .id(id.clone())
        .h(px(ROW))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .text_size(px(ROW_TEXT))
        .cursor_pointer()
        .relative()
        .when_some(fill, |row, fill| row.bg(fill).text_color(palette.foreground))
        // The fill fades under the pointer; a selected or picked row is filled already.
        .when(fill.is_none(), |row| {
            row.child(crate::motion::hover_fill("hover", palette.hover, 8.))
        })
        // Hover is set on every row, selected or not: left off a selected row, it kept the last hover's bright text
        // once the row lost its selection.
        .hover(move |style| style.text_color(palette.foreground))
        .when(!selected, |row| row.text_color(palette.secondary))
        .active(|style| style.opacity(0.85))
        .when_some(mark, |row, mark| {
            row.child(if picked { picked_mark(palette) } else { mark })
        })
        // The row's text: its title, and a named session's name. A person picks a session by its name, so the name
        // shows whole up to `ROW_NAME_SHARE` of the text and the title takes the rest. A long title fades out at its
        // right edge (`title_fade.rs`), the name's tag ends in an ellipsis, and with `title_tooltip` hovering the
        // title shows both whole (a Code row shows its card instead).
        .child({
            let tip = row_tip(&title, name);
            let tag = format!("{id}-name");
            let shown = title.clone();
            h_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(8.))
                .child(crate::motion::retitle(
                    div()
                        .id("title")
                        .debug_selector(move || selector)
                        .relative()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .when(title_tooltip, |text| {
                            text.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        })
                        .child(super::title_fade::fading_title(title)),
                    &shown,
                    retitled,
                ))
                .when_some(name, |text, name| {
                    let selector = format!("{tag}={name}");
                    text.child(
                        session_name_tag(name, relative(ROW_NAME_SHARE).into(), palette)
                            .debug_selector(move || selector),
                    )
                })
        })
        .when_some(age, |row, age| row.child(hint(age, palette)))
}

/// A row's hover text: its whole title, and a named session's whole name, which its tag may cut.
pub(super) fn row_tip(title: &SharedString, name: Option<&str>) -> SharedString {
    match name {
        Some(name) => format!("{title} · name: {name}").into(),
        None => title.clone(),
    }
}

/// A picked row's mark: a filled primary dot with a check, in the state mark's 16px box.
pub(super) fn picked_mark(palette: Palette) -> AnyElement {
    div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(14.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.primary)
                .child(glyph(Lucide::Check, palette.primary_foreground).size(px(10.))),
        )
        .into_any_element()
}

/// The box a session's mark is drawn in.
const MARK: f32 = 16.;

/// A Code session's state as a shape in a 16px box (canon "Every row state, by shape"): a blue dot when it needs the
/// person or holds a reply they have not read (`--nx-status-info`, the same dot on every surface), a turning arc while
/// it runs, a grey dot at rest, a red cross when it failed. Waiting is a still dot: nothing moves while the app waits on
/// the person. A finished session has no mark ([`row_mark`]). Work left in the background keeps the app's ring with a
/// dot going round it, which the canon does not draw. The moving shapes are `sidebar_marks::moving`.
pub(super) fn status_mark(id: &str, status: Status, palette: Palette) -> AnyElement {
    let frame = div()
        .relative()
        .size(px(MARK))
        .flex_none()
        .flex()
        .items_center()
        .justify_center();
    let dot = |color: Hsla| div().size(px(DOT)).flex_none().rounded_full().bg(color);
    match status {
        // In the sidebar's list, a moving shape is drawn over the list rather than in it (`sidebar_marks.rs`).
        Status::Running => frame
            .child(
                super::sidebar_marks::still(id, status, palette)
                    .unwrap_or_else(|| super::sidebar_marks::moving(id, status, palette)),
            )
            .into_any_element(),
        Status::NeedsYou => frame
            .child(
                super::sidebar_marks::still(id, status, palette)
                    .unwrap_or_else(|| dot(palette.status_info).into_any_element()),
            )
            .into_any_element(),
        // A faint ring in the working colour with a dot going round it; an unread reply adds a dot in its middle. The
        // ring, both dots and the turn are one shape (`sidebar_marks::moving`), drawn from one centre. Drawn apart, the
        // ring and the unread dot snapped to different device pixels at a fractional scale, and sat off each other.
        Status::Background | Status::BackgroundUnread => {
            let at = px((MARK - super::sidebar_marks::ORBIT) / 2.);
            frame
                .child(
                    div()
                        .absolute()
                        .top(at)
                        .left(at)
                        .size(px(super::sidebar_marks::ORBIT))
                        .child(
                            super::sidebar_marks::still(id, status, palette)
                                .unwrap_or_else(|| super::sidebar_marks::moving(id, status, palette)),
                        ),
                )
                .into_any_element()
        }
        // The background mark's ring with still clock hands, in its place: it does not move, so it is drawn here, not
        // over the list (`sidebar_marks::wake_mark`).
        Status::Scheduled | Status::ScheduledUnread => {
            let at = px((MARK - super::sidebar_marks::ORBIT) / 2.);
            frame
                .child(
                    div()
                        .absolute()
                        .top(at)
                        .left(at)
                        .size(px(super::sidebar_marks::ORBIT))
                        .child(super::sidebar_marks::wake_mark(
                            status == Status::ScheduledUnread,
                            palette,
                        )),
                )
                .into_any_element()
        }
        Status::Failed => frame
            .child(glyph(Lucide::X, palette.status_failed).size(px(12.)))
            .into_any_element(),
        Status::Idle => frame.child(dot(palette.icon)).into_any_element(),
    }
}

/// The state dots' size (canon `.nx-part-dot`).
const DOT: f32 = 7.;

/// The mark a session row ends with, by its state: none at rest, so a mark always says something (work, a wait, an
/// unread reply, a failure, a wake-up); else its state. A grey dot at rest told the person nothing.
pub(super) fn row_mark(status: Status) -> Option<Status> {
    match status {
        Status::Idle => None,
        status => Some(status),
    }
}

/// A row's state slot (canon `.nx-part-right`'s 16px box): its mark, or nothing in the same width, so titles end in
/// one column whatever the state.
pub(super) fn state_slot(mark: Option<AnyElement>) -> AnyElement {
    mark.unwrap_or_else(|| div().size(px(MARK)).flex_none().into_any_element())
}

/// A section's head, as Pinned's (canon `head()`): 32px high, 10px under what is above it, the row's text
/// size at medium weight.
pub(super) fn group_head(title: impl Into<SharedString>, palette: Palette) -> Div {
    let title: SharedString = title.into();
    group_head_frame(palette).child(title)
}

/// The gap over a group head, between it and the list above.
pub(super) const HEAD_GAP: f32 = 10.;

/// A group head with no title yet: a section's puts its name or name field in it, then its ⋯.
pub(super) fn group_head_frame(palette: Palette) -> Div {
    h_flex()
        .h(px(ROW))
        .mt(px(HEAD_GAP))
        .pl(px(8.))
        .pr(px(4.))
        .text_size(px(ROW_TEXT))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.foreground)
}

/// The word for a session's state while it works or waits on the person: the hover card and the Agents tab's side
/// chats say it. None at rest or failed. The sidebar's rows show only the mark (canon: no state word, no age).
pub(super) fn state_word(status: Status, palette: Palette) -> Option<AnyElement> {
    session_state_word(status, 0, palette)
}

/// [`state_word`] for a Code session whose agent left `background` things running: "In background · 2". The hover
/// card says it; the session's row in the list says no word at all, only its mark.
pub(super) fn session_state_word(status: Status, background: usize, palette: Palette) -> Option<AnyElement> {
    Some(
        div()
            .flex_none()
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.muted)
            .child(state_text(status, background)?)
            .into_any_element(),
    )
}

/// The words of [`session_state_word`].
pub(super) fn state_text(status: Status, background: usize) -> Option<SharedString> {
    Some(match status {
        Status::Running => tr("Working"),
        Status::NeedsYou => tr("Needs you"),
        Status::Background | Status::BackgroundUnread if background > 0 => tr("In background · {count}")
            .replace("{count}", &background.to_string())
            .into(),
        Status::Background | Status::BackgroundUnread => tr("In background"),
        Status::Scheduled | Status::ScheduledUnread => tr("Scheduled"),
        Status::Failed | Status::Idle => return None,
    })
}

/// The strongest state among sessions, for a group that hides them (a folded project): needing the person outranks
/// working, working outranks work left in the background, and that outranks a wake-up. None when none of them works,
/// waits or is scheduled.
pub(super) fn loudest(statuses: impl IntoIterator<Item = Status>) -> Option<Status> {
    let rank = |status: Status| match status {
        Status::NeedsYou => 4,
        Status::Running => 3,
        Status::Background | Status::BackgroundUnread => 2,
        Status::Scheduled | Status::ScheduledUnread => 1,
        Status::Failed | Status::Idle => 0,
    };
    statuses
        .into_iter()
        .filter(|status| rank(*status) > 0)
        .max_by_key(|status| rank(*status))
        // A folded group says only that something runs behind it, not that a reply waits in one of its sessions.
        .map(|status| match status {
            Status::BackgroundUnread => Status::Background,
            Status::ScheduledUnread => Status::Scheduled,
            status => status,
        })
}

/// A place's shortcut at its row's end (canon `.nx-navrow .end`): one run of mono text, 12px, faint, with no space
/// between the keys ("⌘J"; "Ctrl+J" off the Mac).
pub(super) fn shortcut_hint(keys: &str, palette: Palette) -> impl IntoElement {
    div()
        .flex_none()
        .font_family("monospace")
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(compact_keys(keys))
}

/// A shortcut written key by key ("⌘ J", "Ctrl Shift J"), as one run: the Mac's symbols touch ("⌘J", "⇧⌘J"), and
/// named keys join with "+" ("Ctrl+J").
pub(super) fn compact_keys(keys: &str) -> String {
    let named = keys
        .split(' ')
        .any(|key| key.chars().count() > 1 && key.chars().all(char::is_alphanumeric));
    keys.split(' ')
        .filter(|key| !key.is_empty())
        .collect::<Vec<_>>()
        .join(if named { "+" } else { "" })
}

/// Ages and shortcut hints: mono, 11px, faint.
pub(super) fn hint(text: impl Into<SharedString>, palette: Palette) -> impl IntoElement {
    div()
        .flex_none()
        .font_family("monospace")
        .text_size(px(11.))
        .text_color(palette.faint)
        .child(text.into())
}

/// A sidebar row's name tag takes at most this share of the row's text (its title and its tag). A person picks a
/// session by its name, so the name comes first and the title takes what is left; past the share the name is cut too.
/// The row's hover text carries the whole title and name.
pub(super) const ROW_NAME_SHARE: f32 = 0.6;
/// The top bar's name tag is at most this wide: a 40-character name is cut there.
pub(super) const TITLE_NAME_MAX: f32 = 120.;

/// A named session's name (`nexus_workbench::session_name`), as the app's small tag (`ui::badge`), at most `max` wide
/// and cut with an ellipsis.
pub(super) fn session_name_tag(name: &str, max: Length, palette: Palette) -> Div {
    crate::pages::ui::badge(name.to_string(), palette).max_w(max).truncate()
}

fn count(count: usize, palette: Palette) -> impl IntoElement {
    div()
        .px(px(7.))
        .rounded_full()
        // The Frost board's count chip: ink at 7% under the primary text, a quiet pill rather than a black slab.
        .bg(if palette.dark {
            gpui_kit::white().opacity(0.07)
        } else {
            gpui_kit::black().opacity(0.07)
        })
        .font_family("monospace")
        .text_size(px(11.5))
        .text_color(palette.foreground)
        .child(if count >= 50 {
            "50+".to_string()
        } else {
            count.to_string()
        })
}

pub(super) fn note(text: SharedString, color: Hsla) -> impl IntoElement {
    div().px(px(8.)).py(px(6.)).text_xs().text_color(color).child(text)
}

/// A 22px icon button for a row's own actions.
pub(super) fn small_button(id: impl Into<ElementId>, icon: Lucide, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|style| style.bg(palette.selected))
        .child(glyph(icon, palette.icon).size(px(14.)))
}

fn icon_button(id: &'static str, icon: Lucide, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::tokens::radius::CONTROL))
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .active(|style| style.opacity(0.8))
        .child(glyph(icon, palette.icon).size(px(16.)))
}

const MENU_ROW_HEIGHT: f32 = 30.;

pub(super) fn menu_row(
    id: &'static str,
    icon: Lucide,
    label: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    menu_row_still(id, icon, label, palette)
        .cursor_pointer()
        .hover(|style| menu_item_hover(style, palette))
}

/// [`menu_row`] with no pointer and no hover, for a row that is drawn but unavailable.
pub(super) fn menu_row_still(
    id: &'static str,
    icon: Lucide,
    label: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    menu_row_with_icon_color(id, icon, label, palette.icon)
}

pub(super) fn menu_row_with_icon_color(
    id: &'static str,
    icon: Lucide,
    label: impl IntoElement,
    icon_color: Hsla,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(MENU_ROW_HEIGHT))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .child(glyph(icon, icon_color).size(px(16.)))
        .child(label)
}

/// Rows of grey bars, breathing, until the list arrives.
pub(super) fn render_skeleton(palette: Palette, rows: usize) -> impl IntoElement {
    let widths = [0.7, 0.85, 0.6, 0.75, 0.5, 0.8];
    v_flex()
        .pt(px(8.))
        .gap(px(14.))
        .px(px(8.))
        .children(
            widths
                .into_iter()
                .take(rows)
                .map(|width| div().h(px(10.)).w(relative(width)).rounded(px(4.)).bg(palette.selected)),
        )
        .with_animation(
            "sessions-loading",
            Animation::new(motion::PULSE)
                .repeat()
                .with_max_fps(crate::motion::LOOP_FPS)
                .with_easing(pulsating_between(0.4, 0.9)),
            |column, delta| column.opacity(delta),
        )
}

#[cfg(test)]
mod tests {
    use super::{compact_keys, loudest, row_mark, state_text};
    use crate::code::Status;

    #[test]
    fn a_folded_project_shows_its_loudest_session() {
        use Status::*;
        assert_eq!(loudest([Idle, Running, Failed]), Some(Running));
        assert_eq!(loudest([Running, NeedsYou, Running]), Some(NeedsYou));
        assert_eq!(loudest([NeedsYou, Running]), Some(NeedsYou));
        assert_eq!(loudest([Idle, Failed]), None);
        assert_eq!(loudest([]), None);
        assert_eq!(loudest([Idle, BackgroundUnread]), Some(Background));
        assert_eq!(loudest([Background, Running]), Some(Running));
        assert_eq!(loudest([Background, NeedsYou]), Some(NeedsYou));
        // A wake-up is quieter than work that runs, and louder than rest.
        assert_eq!(loudest([Idle, ScheduledUnread]), Some(Scheduled));
        assert_eq!(loudest([Scheduled, Background]), Some(Background));
        assert_eq!(loudest([Failed, Scheduled]), Some(Scheduled));
    }

    #[test]
    fn a_session_at_rest_has_no_mark_and_every_other_state_keeps_its_own() {
        use Status::*;
        assert_eq!(row_mark(Idle), None);
        for status in [
            NeedsYou,
            Running,
            Failed,
            Background,
            BackgroundUnread,
            Scheduled,
            ScheduledUnread,
        ] {
            assert_eq!(row_mark(status), Some(status));
        }
    }

    #[test]
    fn shortcut_hints_have_no_space_between_keys() {
        assert_eq!(compact_keys("⌘ J"), "⌘J");
        assert_eq!(compact_keys("⌘ N"), "⌘N");
        assert_eq!(compact_keys("⌘ K"), "⌘K");
        assert_eq!(compact_keys("Ctrl K"), "Ctrl+K");
        assert_eq!(compact_keys("⇧ ⌘ J"), "⇧⌘J");
        assert_eq!(compact_keys("Ctrl J"), "Ctrl+J");
        assert_eq!(compact_keys("Ctrl Shift J"), "Ctrl+Shift+J");
    }

    #[test]
    fn the_hover_card_counts_what_runs_in_the_background() {
        use Status::*;
        assert_eq!(state_text(Background, 2).as_deref(), Some("In background · 2"));
        assert_eq!(state_text(BackgroundUnread, 1).as_deref(), Some("In background · 1"));
        // An older host sends no list: no count.
        assert_eq!(state_text(Background, 0).as_deref(), Some("In background"));
        assert_eq!(state_text(Running, 3).as_deref(), Some("Working"));
        assert_eq!(state_text(Idle, 3), None);
    }
}
