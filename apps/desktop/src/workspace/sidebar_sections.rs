//! The sections the person made, drawn over the projects (Claude's "New section", canon
//! `interfaces.sessions.sidebar.custom-sections`): each a plain head, as Pinned's and Recents' (`sidebar::group_head`),
//! with the sessions moved into it under it, from any project. Their rows are the projects' rows. A click on its head
//! folds it and opens it again, as a project's does (`Sidebar::fold_section`, `folded_sections`): its rows fold over
//! `motion::UI_LONG`, and its head then shows the loudest state behind it. Past five rows it shows "Show N more", and a
//! row that needs the person or runs always shows, as in a project. Which rows go where is `session_sections.rs`; the
//! sections themselves are kept with the sidebar's order (`project_groups.rs`).

use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::MenuTrigger as _;
use super::code_dock::{menu_box, menu_divider};
use super::folder_motion::Transition;
use super::notice_host::NoticeDo;
use super::overlay::Overlay;
use super::overlay::OverlaySlot as _;
use super::session_drag::RowSlot;
use super::session_drop::{Facts, Place, Target};
use super::session_sections::Filed;
use super::sidebar::{HEAD_GAP, ROW, ROW_TEXT, SESSION_INDENT, Sidebar, SidebarEvent, group_head_frame, small_button};
use gpui_kit::assets::IconName as Lucide;

/// The section head's + and ⋯, two small buttons and the gap between them wide, as a project head's (board H3).
const ACTIONS: f32 = 46.;
/// The section menu's width, as the board draws it.
const MENU_WIDTH: f32 = 240.;
use super::{View, Workspace};
use crate::code::{CodeSession, Status};
use crate::i18n::tr;
use crate::motion;
use crate::palette::Palette;
use crate::project_groups::{DEFAULT_SECTION, Section, section_key};
use crate::ui::tooltip::Tip as _;

/// A section's name being edited in its head. `new`: the section was just made, so Esc takes it away again while it
/// is empty.
pub(super) struct SectionRenaming {
    pub id: String,
    pub new: bool,
    pub input: Entity<InputState>,
    pub _subscription: Subscription,
}

impl Workspace {
    /// New section, from a project's or a section's menu or a session's Move to section page: a head over the projects
    /// with its name to type (board M2). From a session's menu, the session goes in it.
    pub(super) fn new_section(&mut self, moving: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_project_menu();
        self.overlay.close_session_menu();
        self.overlay.close_section_menu();
        self.finish_section_rename(false, cx);
        let id = self
            .groups
            .groups
            .add_section(&tr("New section"), crate::code::now_ms());
        self.save_groups();
        if let Some(session) = moving {
            self.move_to_section(&session, Some(id.clone()), cx);
        }
        // Its head can be out of the list's sight: the list was scrolled down to the menu it came from.
        self.sidebar
            .edit(cx, |sidebar, cx| sidebar.reveal(&section_key(&id), cx));
        self.begin_section_rename(&id, true, window, cx);
    }

    /// New section from section `above`'s menu: the new one goes just under it, not under all the others.
    pub(super) fn new_section_below(&mut self, above: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.new_section(None, window, cx);
        // `new_section` adds it at the bottom (`Groups::add_section`).
        let Some(id) = self.groups.groups.sections().last().map(|section| section.id.clone()) else {
            return;
        };
        if self.groups.groups.move_section_below(&id, above) {
            self.save_groups();
            cx.notify();
        }
    }

    /// Edit section `id`'s name in its head: Enter or a click away saves it, Esc keeps the old one.
    pub(super) fn begin_section_rename(&mut self, id: &str, new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self
            .groups
            .groups
            .sections()
            .iter()
            .find(|section| section.id == id)
            .map(|section| section.name.clone())
        else {
            return;
        };
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(name, window, cx);
            state
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.finish_section_rename(false, cx);
            }
        });
        input.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        self.org_scope.project_ui.section_renaming = Some(SectionRenaming {
            id: id.to_string(),
            new,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Ends the section rename going on, saving its name, or, `cancel`led, keeping the old one. A new section left
    /// empty and unnamed goes away again. False when no rename went on.
    pub(super) fn finish_section_rename(&mut self, cancel: bool, cx: &mut Context<Self>) -> bool {
        let Some(renaming) = self.org_scope.project_ui.section_renaming.take() else {
            return false;
        };
        let name = renaming.input.read(cx).value().trim().to_string();
        let empty = self.groups.groups.section_sessions(&renaming.id).is_empty();
        if renaming.new && empty && (cancel || name.is_empty()) {
            self.groups.groups.remove_section(&renaming.id);
        } else if !cancel && !name.is_empty() {
            self.groups.groups.rename_section(&renaming.id, &name);
        }
        self.save_groups();
        cx.notify();
        true
    }

    /// Move to section: session `id` into section `to`, or, with None, back to its own project. It asks the drop's
    /// rule (`session_drop.rs`), so the menu does what dragging the row there does.
    pub(super) fn move_to_section(&mut self, id: &str, to: Option<String>, cx: &mut Context<Self>) {
        self.overlay.close_session_menu();
        let Some(session) = self.session_by_id(id) else {
            cx.notify();
            return;
        };
        let drag = Facts {
            id: session.id.clone(),
            project: session.project_id.clone(),
            from: self.listed_place(session),
            pinned: session.pinned,
            linked: super::session_tree::listed_parent(session).is_some(),
            reorder_only: false,
            with: Vec::new(),
        };
        let target = match to {
            Some(section) => Target::Section(section),
            None => Target::Project {
                lead: session.project_id.clone(),
                members: Rc::from(vec![session.project_id.clone()]),
            },
        };
        if let Some(plan) = super::session_drop::plan(&drag, &target) {
            self.land_session(&drag, &target, &plan, cx);
        }
        cx.notify();
    }

    /// ⋯ on a section's head: opens its menu, or closes it.
    pub(super) fn toggle_section_menu(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.overlay.section_menu().is_some_and(|open| open == id) {
            self.overlay.close_section_menu();
        } else {
            self.open_overlay(Overlay::SectionMenu(id.to_string()));
        }
        cx.notify();
    }

    /// The "+" on a section's head: New session, as a project's "+" opens it. A section spans projects, so it opens on the
    /// project of the section's top session when that one answers, else on the one New session opens on; the person
    /// can pick another there. The session they start goes in the section, on top (`hold_section_start`). With
    /// Settings › Appearance › Section in New session on, New session's section chip shows the pick and can change it;
    /// off, a session started anywhere else goes in no section, and the person moves it later.
    pub(super) fn new_session_in_section(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_section_menu();
        self.finish_section_rename(false, cx);
        match self.section_lead_project(id) {
            Some(project) => self.open_new_code_in(project, window, cx),
            None => self.start_new_session(window, cx),
        }
        self.groups.section_pending = Some(id.to_string());
        cx.notify();
    }

    /// A pick on the new session's section chip (`section_pick.rs`): the session goes in section `to` once it is made,
    /// or, with None, stays in its project.
    pub(super) fn pick_new_session_section(&mut self, to: Option<String>, cx: &mut Context<Self>) {
        self.overlay.close_launch_menu();
        self.groups.section_pending = to;
        cx.notify();
    }

    /// New section on the new session's section chip: a section over the projects, picked for the session, with its
    /// name to type in its head, as the session menu's New section does (board M2).
    pub(super) fn new_section_for_new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_launch_menu();
        self.finish_section_rename(false, cx);
        let id = self
            .groups
            .groups
            .add_section(&tr("New section"), crate::code::now_ms());
        self.save_groups();
        self.groups.section_pending = Some(id.clone());
        self.sidebar
            .edit(cx, |sidebar, cx| sidebar.reveal(&section_key(&id), cx));
        self.begin_section_rename(&id, true, window, cx);
    }

    /// The project of section `id`'s top session, as the section lists it, when the project is on this computer or on
    /// a server that answers.
    pub(super) fn section_lead_project(&self, id: &str) -> Option<String> {
        let mut sessions: Vec<&CodeSession> = self
            .projects
            .iter()
            .flat_map(|project| &project.sessions)
            .filter(|session| !session.archived && !session.settled)
            .filter(|session| {
                self.groups
                    .groups
                    .section_of(&session.id)
                    .is_some_and(|section| section.id == id)
            })
            .collect();
        // Newest first, as a list shows the sessions its order does not name yet.
        sessions.sort_by_key(|session| std::cmp::Reverse(session.acted_at));
        let order = self.groups.groups.session_order(&section_key(id));
        let top = super::session_order::arrange(sessions, order).into_iter().next()?;
        let project = self
            .projects
            .iter()
            .find(|project| project.id == top.project_id && !project.empty_workspace)?;
        // As a project's "+" picks a copy that answers (`sidebar.rs`).
        let connected =
            |status: &nexus_remote::machine::Status| matches!(status, nexus_remote::machine::Status::Connected { .. });
        let answers = project.machine.as_deref().is_none_or(|machine| {
            self.servers
                .iter()
                .any(|server| server.id == machine && connected(&server.status))
                || self
                    .cloud_ui
                    .sessions
                    .machines()
                    .iter()
                    .any(|cloud| cloud.id == machine && connected(&cloud.status))
        });
        answers.then(|| project.id.clone())
    }

    /// A Code session `draft` starts from New session in `project` (None for a cloud start): one a section's "+"
    /// opened goes in that section as soon as the store lists it (`claim_section_starts`), and for sure once the
    /// runner says it is made (`file_section_start`). One with no project goes in none, as a section lists only
    /// projects' sessions.
    pub(super) fn hold_section_start(&mut self, draft: &str, project: Option<&str>) {
        if let Some(section) = self.groups.section_pending.take()
            && !self.code_form.plain
        {
            let project = project.filter(|project| !project.is_empty()).map(str::to_string);
            let known = self
                .projects
                .iter()
                .flat_map(|project| &project.sessions)
                .map(|session| session.id.clone())
                .collect();
            let start = super::sidebar_groups::SectionStart {
                section,
                project,
                known,
                since: crate::code::now_ms(),
                claimed: None,
            };
            self.groups.section_starts.insert(draft.to_string(), start);
        }
    }

    /// The store was read again: a session a section's start makes can be listed before its runner says it is made.
    /// It goes in the section at once, so it never shows in its project first. It is the session the person started
    /// (no agent's), in the start's project, made since, that was not listed when it started.
    pub(super) fn claim_section_starts(&mut self) {
        // Remote clocks can run a little behind this computer's.
        const SKEW_MS: i64 = 60_000;
        let mut claimed = Vec::new();
        for start in self.groups.section_starts.values_mut() {
            if start.claimed.is_some() {
                continue;
            }
            let taken: Vec<&str> = claimed.iter().map(|(id, _): &(String, String)| id.as_str()).collect();
            let made = self
                .projects
                .iter()
                .filter(|project| start.project.as_ref().is_none_or(|id| *id == project.id))
                .flat_map(|project| &project.sessions)
                .filter(|session| {
                    // A cloud start names no project: a session made here meanwhile is not the one it makes.
                    (start.project.is_some() || session.machine.is_some())
                        && session.linked.is_none()
                        && session.parent.is_none()
                        && session.created_at >= start.since - SKEW_MS
                        && !start.known.contains(&session.id)
                        && !taken.contains(&session.id.as_str())
                        && self.groups.groups.section_of(&session.id).is_none()
                })
                .max_by_key(|session| session.created_at);
            if let Some(session) = made {
                start.claimed = Some(session.id.clone());
                claimed.push((session.id.clone(), start.section.clone()));
            }
        }
        let mut filed = false;
        for (session, section) in claimed {
            if self.groups.groups.sections().iter().any(|one| one.id == section) {
                self.groups.groups.file_in_section(&session, Some(&section));
                filed = true;
            }
        }
        if filed {
            self.save_groups();
        }
    }

    /// Code session `draft` was made as `id`: one started from a section's "+" goes in it, on top of its unpinned
    /// rows, as a session its order does not name yet shows (`session_order::arrange`). A section deleted meanwhile
    /// takes nothing. Another session taken for it before (`claim_section_starts`) goes back to its project.
    pub(super) fn file_section_start(&mut self, draft: &str, id: &str) {
        let Some(start) = self.groups.section_starts.remove(draft) else {
            return;
        };
        let mut changed = false;
        if let Some(other) = start.claimed.filter(|claimed| claimed != id)
            && self
                .groups
                .groups
                .section_of(&other)
                .is_some_and(|section| section.id == start.section)
        {
            self.groups.groups.file_in_section(&other, None);
            changed = true;
        }
        if self.groups.groups.sections().iter().any(|one| one.id == start.section) {
            self.groups.groups.file_in_section(id, Some(&start.section));
            changed = true;
        }
        if changed {
            self.save_groups();
        }
    }

    /// The person moved `session` to another list (a drop, or Move to section) before its runner said it was made: the
    /// start that holds it for a section lets it go, so `file_section_start` does not file it back there.
    pub(super) fn release_section_start(&mut self, session: &str) {
        self.groups
            .section_starts
            .retain(|draft, start| draft != session && start.claimed.as_deref() != Some(session));
    }

    /// Move up or Move down in a section's menu: one place among the sections.
    pub(super) fn move_section(&mut self, id: &str, up: bool, cx: &mut Context<Self>) {
        self.overlay.close_section_menu();
        if self.groups.groups.move_section(id, up) {
            self.save_groups();
        }
        cx.notify();
    }

    /// Delete section: no session goes with it. Each goes back to its project, at its place there, so it asks nothing,
    /// and the notice offers Undo (board E2). Answers the notice's id.
    pub(super) fn delete_section(&mut self, id: &str, cx: &mut Context<Self>) -> Option<u64> {
        self.overlay.close_section_menu();
        self.finish_section_rename(true, cx);
        let removed = self.groups.groups.remove_section(id);
        cx.notify();
        let removed = removed?;
        self.save_groups();
        // Its fold goes with it; Undo folds it again.
        let folded = self.sidebar.edit(cx, |sidebar, _| {
            sidebar.section_fold_motion.remove(id);
            sidebar.section_show_all.remove(id);
            sidebar.section_hover_motion.remove(id);
            let folded = sidebar.folded_sections.remove(id);
            sidebar.save_folds();
            folded
        });
        let text = tr("Deleted {name}").replace("{name}", &removed.section.name);
        Some(self.show_notice(
            text,
            Some(("Undo", NoticeDo::RestoreSection(removed, folded))),
            nexus_desktop_core::notice::UNDO,
            cx,
        ))
    }

    /// Undo on a deleted section's notice: it comes back in its place, with its sessions in their order, and folded
    /// if it was.
    pub(super) fn restore_section(
        &mut self,
        removed: crate::project_groups::RemovedSection,
        folded: bool,
        cx: &mut Context<Self>,
    ) {
        if folded {
            let id = removed.section.id.clone();
            self.sidebar.edit(cx, move |sidebar, cx| {
                sidebar.folded_sections.insert(id);
                sidebar.save_folds();
                cx.notify();
            });
        }
        self.groups.groups.restore_section(removed);
        self.save_groups();
        cx.notify();
    }

    /// A section's menu, drawn as the session menu is (no icons, groups cut by a line) and anchored under the head's
    /// right edge as a project's menu is (board H3): New section, then Rename, Move up, Move down, then Delete section.
    fn render_section_menu(&self, section: &Section, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let id = section.id.clone();
        let sections = self.groups.groups.sections();
        let at = sections.iter().position(|one| one.id == id).unwrap_or_default();
        let (first, last) = (at == 0, at + 1 >= sections.len());
        let item = |key: &str, label: SharedString| {
            let selector = format!("section-{key}-{id}");
            h_flex()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector)
                .h(px(30.))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|style| super::menu_item_hover(style, palette))
                .child(div().flex_1().truncate().child(label))
        };
        // Move up on the top section, or Move down on the last, does nothing: shown, but off.
        let step = |key: &str, label: SharedString, off: bool, up: bool| {
            let row = item(key, label);
            if off {
                row.opacity(0.4)
                    .cursor_default()
                    .on_click(|_, _, cx| cx.stop_propagation())
            } else {
                let id = id.clone();
                row.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.move_section(&id, up, cx);
                }))
            }
        };
        let rename = item("rename", tr("Rename")).on_click(cx.listener({
            let id = id.clone();
            move |this, _, window, cx| {
                cx.stop_propagation();
                this.overlay.close_section_menu();
                this.begin_section_rename(&id, false, window, cx);
            }
        }));
        // New section comes first, over a line, as in a project's menu (board M4). It goes just under this one.
        let new_section = item("new-section", tr("New section")).on_click(cx.listener({
            let id = id.clone();
            move |this, _, window, cx| {
                cx.stop_propagation();
                this.new_section_below(&id, window, cx);
            }
        }));
        let up = step("move-up", tr("Move up"), first, true);
        let down = step("move-down", tr("Move down"), last, false);
        let delete = item("delete", tr("Delete section"))
            .text_color(palette.destructive)
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.delete_section(&id, cx);
                }
            }));
        div().absolute().right_0().top(px(ROW)).child(
            deferred(
                anchored()
                    .anchor(Anchor::TopRight)
                    .offset(point(px(0.), px(2.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        menu_box(SharedString::from(format!("section-menu-{id}")), MENU_WIDTH, palette)
                            .text_size(px(ROW_TEXT))
                            .font_weight(FontWeight::NORMAL)
                            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                this.overlay.close_section_menu();
                                cx.notify();
                            }))
                            .child(new_section)
                            .child(menu_divider(palette))
                            .child(rename)
                            .child(up)
                            .child(down)
                            // The default section holds the sessions with no folder: it stays.
                            .when(id != DEFAULT_SECTION, |menu| {
                                menu.child(menu_divider(palette)).child(delete)
                            }),
                    ),
            )
            .with_priority(1),
        )
    }
    /// The sections, top first, each with its rows. A search shows only the sections it found sessions in. The default
    /// section (`project_groups::DEFAULT_SECTION`) also lists `chats`, the chats in no project, and, as Recents did,
    /// shows only when it has rows or a failed read of the chats to say. Each comes with its key ([`section_key`]). With
    /// `mixed`, the new design's one list, a section drags anywhere in it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_sections(
        &self,
        sb: &Sidebar,
        filed: Vec<Filed<'_>>,
        chats: Vec<&crate::model::SessionSummary>,
        filtering: bool,
        mixed: Option<std::rc::Rc<[String]>>,
        now_ms: i64,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(String, AnyElement)> {
        let mut chats = Some(chats);
        let sessions = self.chat_sessions.state(cx);
        let chats_failed = sessions.error().is_some() && sessions.list().is_empty() && self.account_gateway().is_some();
        filed
            .into_iter()
            .filter_map(|filed| {
                let default = filed.section.id == DEFAULT_SECTION;
                let chats = if default {
                    chats.take().unwrap_or_default()
                } else {
                    Vec::new()
                };
                let empty = filed.sessions.is_empty() && chats.is_empty();
                let hide = if default {
                    empty && !chats_failed
                } else {
                    filtering && empty
                };
                let key = section_key(&filed.section.id);
                let mixed = mixed.clone();
                (!hide).then(|| {
                    (
                        key,
                        self.render_section(sb, filed, chats, filtering, mixed, now_ms, palette, window, cx),
                    )
                })
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_section(
        &self,
        sb: &Sidebar,
        filed: Filed<'_>,
        chats: Vec<&crate::model::SessionSummary>,
        filtering: bool,
        mixed: Option<std::rc::Rc<[String]>>,
        now_ms: i64,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let section = filed.section;
        let key = section_key(&section.id);
        // The order the person dragged them in; a search lists them as found. Rows do not move under the pointer
        // (`sidebar_hold.rs`), as a project's.
        let active = if filtering {
            filed.sessions
        } else {
            let ordered = super::session_order::arrange(filed.sessions, self.groups.groups.session_order(&key));
            self.hold_sessions(sb, &key, ordered, cx)
        };
        let moment = cx.background_executor().now();
        let full_tree = super::session_tree::tree(&active);
        let expanded = sb.section_show_all.contains(&section.id);
        let (shown, hidden) = self.shown_in_list(&full_tree, filtering || expanded, cx);
        let tree = keep_shown(&full_tree, &shown);
        // A parent's caret folds its subsessions (`session_tree::drawn`); a search folds nothing. A parent still
        // folding keeps them in sight until its motion ends.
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
        let gliding = sb.hold.moving(&key, moment);
        // A search folds nothing, as in a project.
        let folded = !filtering && sb.folded_sections.contains(&section.id);
        let expansion = if filtering {
            Transition::settled(1.)
        } else {
            sb.section_fold_motion
                .get(&section.id)
                .copied()
                .unwrap_or_else(|| Transition::settled(if folded { 0. } else { 1. }))
        };
        // A folded section hides its rows' marks: its head shows the loudest, so work and a wait stay in sight.
        let hidden_state = folded
            .then(|| super::sidebar::loudest(active.iter().map(|session| self.session_mark(session, cx))))
            .flatten();
        // The order on screen, for a drop that moves one of them; a search's partial list moves none.
        let listed: Option<Rc<[String]>> =
            (!filtering).then(|| active.iter().map(|session| session.id.clone()).collect());
        let place = Place::Section(section.id.clone());
        let rows = super::sidebar_marks::in_place_while(expansion.moving() || gliding || folding, || {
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
                    let row =
                        self.render_session_row_at(sb, session, *depth, *family, None, now_ms, palette, window, cx);
                    let row = super::sidebar::rail_work::with_project_letter(self, row, session, *depth, palette);
                    let open = super::sidebar_filter::Open::Code(session.id.clone());
                    let row = self.filter_cursor_mark(sb, row, &open, palette);
                    // A section's row is a drop target as a project's is (`session_drop.rs`): it takes any session.
                    let slot = listed.clone().map(|listed| RowSlot {
                        project: key.clone(),
                        section: Some(section.id.clone()),
                        members: Rc::from(Vec::new()),
                        listed,
                        top: top.to_string(),
                        last: last.to_string(),
                        pinned: pinned.get(top).copied().unwrap_or(session.pinned),
                    });
                    let row = self.drag_row(sb, row, session, place.clone(), *depth, slot, palette, cx);
                    let row = sb.hold.draw(&key, &session.id, row, moment, window);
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
            super::session_tree::nest(rows, palette)
        });
        // The default section's chats, newest first under its sessions, as Recents listed them: five unless the list is
        // expanded or searched, and the open one always.
        let (chat_rows, hidden_chats) = self.section_chat_rows(sb, chats, filtering || expanded, now_ms, palette, cx);
        let chat_count = chat_rows.len();
        let hidden = hidden + hidden_chats;
        let chat_rows = expansion.visible().then_some(chat_rows).unwrap_or_default();
        // The chats that didn't read say so, with the retry, where Recents said it.
        let chats_failed = (section.id == DEFAULT_SECTION && self.account_gateway().is_some())
            .then(|| {
                let sessions = self.chat_sessions.state(cx);
                (sessions.error().is_some() && sessions.list().is_empty()).then_some(())
            })
            .flatten()
            .map(|()| {
                // The line says what failed and offers the retry.
                div()
                    .id("sessions-retry")
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(12.5))
                    .text_color(palette.destructive)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(account) = this.account_gateway() {
                            account.list_sessions();
                        }
                        cx.notify();
                    }))
                    .child(tr("Couldn't load your sessions. Try again"))
            });
        let show_more = (hidden > 0).then(|| {
            let id = section.id.clone();
            show_more_link(format!("section-show-more-{id}"), palette)
                .on_click(sb.on(move |sb, _, _, cx| {
                    sb.section_show_all.insert(id.clone());
                    sb.save_folds();
                    cx.notify();
                }))
                .child(div().underline().child(super::sessions_list::show_more_label(hidden)))
        });
        // An empty section says how to fill it, in one quiet line (board M2).
        let empty = (active.is_empty() && chat_count == 0 && chats_failed.is_none()).then(|| {
            div()
                .px(px(8.))
                .pt(px(4.))
                .pb(px(8.))
                .text_size(px(12.5))
                .text_color(palette.faint)
                .child(tr("Move sessions here from their ⋯ menu, or drag them."))
        });
        let target = || Target::Section(section.id.clone());
        // In select mode the head's round check picks the section's sessions (`sidebar_select.rs`).
        let check = self.group_check(
            sb,
            &key,
            &section.name,
            active.iter().map(|session| session.id.clone()).collect(),
            palette,
            cx,
        );
        let head = self.render_section_head(sb, section, hidden_state, check, palette, cx);
        // The head and foot take a drop. Only the head stays a target once the section folds.
        let head = self.drop_target(sb, head, format!("section-head-{}", section.id), target());
        let foot = expansion.visible().then(|| {
            let foot = v_flex().flex_none().children(show_more).children(empty);
            self.drop_target(
                sb,
                foot.into_any_element(),
                format!("section-foot-{}", section.id),
                target(),
            )
        });
        // The rows fold from their real height, as a project's (`render_projects`): only the rows the limit shows
        // count, with "Show N more" under them, or the empty line.
        // A row under a folding parent counts as far as it shows (`session_tree::openness`).
        let rows_height = sb.row_exits.height(
            tree.iter()
                .zip(&openness)
                .map(|((session, _), open)| (session.id.as_str(), super::session_tree::row_height(session) * open)),
            std::time::Instant::now(),
            cx.reduce_motion(),
        ) - sb.hold.shortfall(&key, moment);
        let empty_line = active.is_empty() && chat_count == 0;
        let height = rows_height + ROW * chat_count as f32 + if empty_line || hidden > 0 { ROW } else { 0. };
        let contents = v_flex()
            .flex_none()
            .children(rows)
            .children(chat_rows)
            .children(chats_failed)
            .children(foot);
        let sessions = expansion.draw(
            div().flex_none().child(contents),
            format!("section-sessions-{}", section.id),
            move |frame, value| {
                // At rest open, the rows take the height they need: the empty line may wrap.
                frame
                    .when(value < 1., |frame| frame.h(px(height * value)).overflow_hidden())
                    .opacity(value)
            },
        );
        // Search shows a partial list; renaming keeps the input free of drag handlers.
        let slot = (!filtering && self.org_scope.project_ui.section_renaming.is_none()).then(|| {
            super::project_drag::ProjectSlot {
                key: key.clone(),
                pinned: false,
                mixed: mixed.is_some(),
                listed: mixed.unwrap_or_else(|| {
                    self.groups
                        .groups
                        .sections()
                        .iter()
                        .map(|section| section_key(&section.id))
                        .collect()
                }),
            }
        });
        let head = if let Some(slot) = &slot {
            self.project_drag_source(head, slot, &section.name, palette, cx)
        } else {
            head
        };
        let body = v_flex().child(head).child(sessions).into_any_element();
        let lit = self.drop_lit(sb, body, &place, section.id.clone(), palette, cx);
        let block = div().mt(px(HEAD_GAP)).child(lit).into_any_element();
        match slot {
            Some(slot) => self.project_drop_target(sb, block, slot, palette, cx),
            None => block,
        }
    }

    /// A section's head: its name, as Pinned's head (canon `head()`), or the field that names it while it is renamed
    /// (board M2). A section just made arrives over `motion::arrive`. On hover its ⋯ slides in, one button wide, as a
    /// project head's actions do (board H3); ⋯ or a right-click opens its menu. A click elsewhere on it folds the
    /// section or opens it, as a project head's does; folded, it shows `hidden_state`, the loudest state of its rows.
    /// In select mode `check`, the section's round check, sits at the head's end, where a project's count is.
    fn render_section_head(
        &self,
        sb: &Sidebar,
        section: &Section,
        hidden_state: Option<Status>,
        check: Option<AnyElement>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = section.id.clone();
        let selector = format!("section-{id}");
        let renaming = self
            .org_scope
            .project_ui
            .section_renaming
            .as_ref()
            .filter(|renaming| renaming.id == id);
        let name = match renaming {
            Some(renaming) => div()
                .id("section-rename")
                .debug_selector(|| "section-rename".into())
                .flex_1()
                .min_w(px(0.))
                // A click in the field edits it, and goes no further.
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(Input::new(&renaming.input).appearance(false))
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .child(section_label(section))
                .into_any_element(),
        };
        let menu_open = self.overlay.section_menu().map(String::as_str) == Some(id.as_str());
        let more = small_button(
            SharedString::from(format!("section-more-{id}")),
            Lucide::Ellipsis,
            palette,
        )
        .debug_selector({
            let id = id.clone();
            move || format!("section-more-{id}")
        })
        .menu_trigger(
            menu_open,
            cx,
            {
                let id = id.clone();
                move |this| this.overlay.section_menu().map(String::as_str) == Some(id.as_str())
            },
            {
                let id = id.clone();
                move |this, _, cx| this.toggle_section_menu(&id, cx)
            },
        );
        let tip: SharedString = tr("New session in {section}")
            .replace("{section}", &section_label(section))
            .into();
        let new = small_button(SharedString::from(format!("section-new-{id}")), Lucide::Plus, palette)
            .debug_selector({
                let id = id.clone();
                move || format!("section-new-{id}")
            })
            .tip_icon(tip)
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.new_session_in_section(&id, window, cx);
                }
            }));
        // While its menu is open, + and ⋯ stay out, as a project's actions do.
        let reveal = if menu_open {
            Transition::settled(1.)
        } else {
            sb.section_hover_motion.get(&id).copied().unwrap_or_default()
        };
        let actions = reveal.draw(
            h_flex()
                .flex_none()
                .overflow_hidden()
                .items_center()
                .gap(px(2.))
                .child(new)
                .child(more),
            format!("section-actions-{id}"),
            move |frame, value| {
                // The row gap closes with them, so a name runs to the edge while they are away.
                frame.w(px(ACTIONS * value)).ml(px(-8. * (1. - value))).opacity(value)
            },
        );
        let renamed = renaming.is_some();
        let checked = check.is_some();
        let head = group_head_frame(palette)
            // The section keeps the frame's gap over it, outside its drop light (`render_section`).
            .mt_0()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .relative()
            .gap(px(8.))
            .rounded(px(crate::tokens::radius::CONTROL))
            .when(!renamed, |head| head.cursor_pointer())
            .hover(|style| style.bg(palette.hover))
            // A click folds it or opens it, as a project head's does; not while its name is edited in it.
            .when(!renamed, |head| {
                let id = id.clone();
                head.on_click(sb.on(move |sb, _, _, cx| {
                    cx.emit(SidebarEvent::ProjectHeadClicked);
                    let folded = sb.folded_sections.contains(&id);
                    sb.fold_section(&id, !folded, cx);
                }))
            })
            .on_hover({
                let id = id.clone();
                sb.on(move |sb, hovered: &bool, _, cx| {
                    sb.section_hover_motion
                        .entry(id.clone())
                        .or_default()
                        .retarget(if *hovered { 1. } else { 0. }, motion::UI);
                    cx.notify();
                })
            })
            .on_mouse_down(MouseButton::Right, {
                let id = id.clone();
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_overlay(Overlay::SectionMenu(id.clone()));
                    cx.notify();
                })
            })
            // The actions slide in on hover, so a press can land where "+" is going before its hitbox is there. This
            // fixed zone, painted under them, keeps that press from folding the section instead, as on a project's. In
            // select mode the actions stay out, so the check holds still under the pointer.
            .when(!checked, |head| {
                head.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(px(4.))
                        .w(px(ACTIONS))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                )
            })
            // The new design marks a section with a list, beside the projects' folders.
            .when(crate::paths::new_design(), |head| {
                head.child(super::glyph(Lucide::List, palette.icon))
            })
            .child(name)
            .when_some(hidden_state, |head, state| {
                let mark = format!("{}{}", super::sidebar_edge_cue::SECTION_MARK, section.id);
                head.child(super::sidebar::status_mark(&mark, state, palette))
            })
            .children(check)
            .when(!checked, |head| head.child(actions))
            // A section just made scrolls the list to its head (sidebar crate, `reveal.rs`).
            .children(
                sb.reveal
                    .marker(|key| key == section_key(&section.id), &sb.filter.scroll),
            )
            .when(menu_open, |head| {
                head.child(self.render_section_menu(section, palette, cx))
            });
        match renaming {
            Some(renaming) if renaming.new => {
                motion::arrive(head, SharedString::from(format!("section-arrive-{}", section.id)), 4.)
                    .into_any_element()
            }
            _ => head.into_any_element(),
        }
    }

    /// The rows of the chats `chats` in a section, newest first, and how many more wait under "Show N more": all of them
    /// with `all`, else five and the open one.
    fn section_chat_rows(
        &self,
        sb: &Sidebar,
        mut chats: Vec<&crate::model::SessionSummary>,
        all: bool,
        now_ms: i64,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, usize) {
        // Stable: chats keep their own order among equal times.
        chats.sort_by_key(|chat| std::cmp::Reverse(chat.at_ms.unwrap_or(i64::MIN)));
        let open = |chat: &crate::model::SessionSummary| {
            matches!(self.view, View::Chat) && self.open_chat.head(cx).is(&chat.id)
        };
        let keep: Vec<bool> = chats.iter().map(|chat| open(chat)).collect();
        let (shown, hidden) = super::sessions_list::limited(&keep, all);
        let rows = chats
            .into_iter()
            .zip(shown)
            .filter(|(_, shown)| *shown)
            .map(|(chat, _)| {
                // Set in under the section's head as its sessions are.
                let row = self.render_chat_row(sb, chat, false, true, now_ms, palette, cx);
                let open = super::sidebar_filter::Open::Chat(chat.id.clone());
                self.filter_cursor_mark(sb, row, &open, palette)
            })
            .collect();
        (rows, hidden)
    }

    /// Which top rows of a list (a project's or a section's) show, and how many hide under "Show N more": five, each
    /// with its linked rows, and any that is open, needs the person, runs or is pinned (`sessions_list::limited`).
    pub(super) fn shown_in_list(
        &self,
        tree: &[(&CodeSession, usize)],
        all: bool,
        cx: &mut Context<Self>,
    ) -> (Vec<bool>, usize) {
        let mut keep: Vec<bool> = Vec::new();
        for (session, depth) in tree {
            if *depth == 0 || keep.is_empty() {
                keep.push(false);
            }
            let open = self.session_open(session);
            let loud = matches!(self.session_mark(session, cx), Status::NeedsYou | Status::Running);
            *keep.last_mut().expect("a top row") |= open || loud || session.pinned;
        }
        super::sessions_list::limited(&keep, all)
    }
}

/// The rows of `tree` whose top row `shown` keeps.
pub(super) fn keep_shown<'a>(tree: &[(&'a CodeSession, usize)], shown: &[bool]) -> Vec<(&'a CodeSession, usize)> {
    let mut top = 0;
    tree.iter()
        .copied()
        .enumerate()
        .filter(|(at, (_, depth))| {
            if *depth == 0 && *at > 0 {
                top += 1;
            }
            shown.get(top).copied().unwrap_or(true)
        })
        .map(|(_, row)| row)
        .collect()
}

/// A section's name as its head shows it. The default section was named "General" in the language of the day it was
/// made; while it keeps that name, it reads in the interface's language. A name the person gave stays as typed.
pub(super) fn section_label(section: &Section) -> SharedString {
    if section.id == DEFAULT_SECTION && section.name == "General" {
        tr("General")
    } else {
        section.name.clone().into()
    }
}

/// "Show N more" under a list (a project's or a section's), in the rows' column.
pub(super) fn show_more_link(id: String, palette: Palette) -> Stateful<Div> {
    gpui_kit::component::h_flex()
        .id(SharedString::from(id.clone()))
        .debug_selector(move || id)
        .h(px(ROW))
        .pl(px(SESSION_INDENT))
        .text_size(px(12.5))
        .text_color(palette.muted)
        .cursor_pointer()
        .hover(|style| style.text_color(palette.foreground))
}

#[cfg(test)]
#[path = "sidebar_sections_tests.rs"]
mod tests;
