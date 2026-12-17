//! Several Code sessions picked in the sidebar at once, in a select mode with its own look.
//!
//! A session's ⋯ menu starts it with **Select** (that session picked); Ctrl-click (Cmd on a Mac) and Shift-click start
//! it too, with the row or the range from the last one clicked. In select mode every session row shows a round check
//! in its indent, a plain click picks or lets go of a row instead of opening it, the places above the list fade, and a
//! head over the list holds a three-state check (every row shown, some, none), the count and **Done**. A bar under the
//! list offers Archive, Settle, Snooze and More (Pin, Delete); Delete asks first, the rest have Undo or are undone by
//! hand. Find (`sidebar_filter.rs`) narrows the list meanwhile: picks it hides stay picked, and the bar counts them.
//! Each group head (a project, a section, "Snoozed", "Settled", "Archived") keeps its icon and shows the same round
//! check at its end, in its count's place: it picks every Code session of the group, folded or not. The rows of an open
//! "Snoozed", "Settled" or "Archived" count as shown. When every pick is archived, Archive becomes Restore.
//! An action, Done or Esc ends the mode. Only Code sessions can be picked: Gateway chats' rows never take part.

use crate::workspace::menu_item_hover;
use std::collections::HashSet;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::api::UpdateArgs;

use super::code_dock::menu_box;
use super::overlay::OverlaySlot as _;
use super::sidebar::Sidebar;
use super::sidebar::{ROW, ROW_TEXT, hint};
use super::{View, Workspace, glyph};
use crate::i18n::tr;
use crate::palette::Palette;
use crate::snooze;
#[cfg(test)]
pub(super) use nexus_desktop_sidebar::picked::Picked;
pub(super) use nexus_desktop_sidebar::picked::{BulkMenu, Check, check_of, hidden};

/// The bar's height, and how far its buttons sit from its edge on every side (the 1px ring included).
const BAR_HEIGHT: f32 = 40.;
const BAR_INSET: f32 = 4.;
/// Where the count starts: the budget card's inset, the card the bar takes the place of.
const BAR_TEXT_INSET: f32 = 12.;

/// A bar button's corner: the bar's less the inset, so the two curves are concentric (`ui/tokens.rs`).
fn bar_button_radius() -> f32 {
    crate::tokens::radius::CARD - BAR_INSET
}

/// The box of the bar's menu `which`: the row ⋯ menu's box and widths (`session_menu.rs`), so the two match. It lies on
/// the floating ground: on a see-through window its `menu` fill sits on glass at the Transparency setting's Blur, on
/// an opaque window the fill is solid (`glass::FloatingGround`).
pub(super) fn bulk_menu_box(which: BulkMenu, palette: Palette) -> Stateful<Div> {
    use crate::tokens::menu::{CONFIRM_WIDTH, MIN_WIDTH, SNOOZE_WIDTH};
    let (id, width) = match which {
        BulkMenu::Snooze => ("bulk-snooze-menu", SNOOZE_WIDTH),
        BulkMenu::More => ("bulk-more-menu", MIN_WIDTH),
        BulkMenu::Delete => ("bulk-delete-menu", CONFIRM_WIDTH),
    };
    menu_box(id, width, palette)
}

/// The round check select mode draws: an empty ring, a filled dot with a check, or with a dash for some.
pub(super) fn round_check(state: Check, palette: Palette) -> Div {
    let dot = div()
        .size(px(14.))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center();
    match state {
        Check::Empty => dot.border_1().border_color(palette.icon),
        Check::All => dot
            .bg(palette.primary)
            .child(glyph(Lucide::Check, palette.primary_foreground).size(px(10.))),
        Check::Some => dot
            .bg(palette.primary)
            .child(glyph(Lucide::Minus, palette.primary_foreground).size(px(10.))),
    }
}

/// A session row's check in select mode, `left` into the row's indent so the title does not move.
pub(super) fn row_check(picked: bool, left: f32, palette: Palette) -> AnyElement {
    div()
        .absolute()
        .left(px(left))
        .top(px((ROW - 14.) / 2.))
        .child(round_check(if picked { Check::All } else { Check::Empty }, palette))
        .into_any_element()
}

/// A group head's check tooltip: what a click on it does to the group's `count` sessions.
fn group_check_tip(state: Check, count: usize, group: &str) -> SharedString {
    match (state, count) {
        (Check::All, _) => tr("Clear {group}").replace("{group}", group).into(),
        (_, 1) => tr("Select the session in {group}").replace("{group}", group).into(),
        _ => tr("Select all {count} in {group}")
            .replace("{count}", &count.to_string())
            .replace("{group}", group)
            .into(),
    }
}

/// How many of the picks are archived, as the bar reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArchivedPicks {
    /// None picked, or at least one is not archived.
    NotAll,
    /// Every pick is archived.
    All,
    /// Every pick is archived, and every archived session is picked: "All in Archived".
    Whole,
}

fn archived_picks<'a>(picked: impl Iterator<Item = &'a str>, archived: impl Iterator<Item = &'a str>) -> ArchivedPicks {
    let archived: HashSet<&str> = archived.collect();
    let picked: HashSet<&str> = picked.collect();
    if picked.is_empty() || !picked.iter().all(|id| archived.contains(id)) {
        ArchivedPicks::NotAll
    } else if picked.len() == archived.len() {
        ArchivedPicks::Whole
    } else {
        ArchivedPicks::All
    }
}

/// The Code sessions of `listed` (each project with the sessions it shows) in the order the sidebar draws them: one
/// group per repository (`repo_groups.rs`), linked sessions under their lead, and nothing of a group whose lead is
/// folded, since the sidebar folds a repository by its lead's id. Nothing either of a section in `folded_sections`,
/// nor of the subsessions under a parent in `folded_parents` (`session_tree::drawn`).
fn drawn_order(
    groups: &crate::project_groups::Groups,
    listed: Vec<(&crate::code::CodeProject, Vec<&crate::code::CodeSession>)>,
    folded: &HashSet<String>,
    folded_sections: &HashSet<String>,
    folded_parents: &HashSet<String>,
) -> Vec<String> {
    let ids = |sessions: &[&crate::code::CodeSession]| {
        super::session_tree::drawn(&super::session_tree::tree(sessions), folded_parents)
            .0
            .into_iter()
            .map(|(session, _)| session.id.clone())
            .collect::<Vec<_>>()
    };
    // The sections first, over the projects (`session_sections.rs`).
    let (filed, listed) = super::session_sections::split(groups, listed);
    let sectioned = filed
        .into_iter()
        .filter(|filed| !folded_sections.contains(&filed.section.id))
        .flat_map(|filed| ids(&filed.sessions));
    let projects = super::repo_groups::group(listed)
        .into_iter()
        .filter(|repo| !folded.contains(&repo.lead.id))
        .flat_map(|repo| ids(&repo.sessions));
    sectioned.chain(projects).collect()
}

impl Workspace {
    /// A click on a Code session's row. Ctrl (Cmd on a Mac) toggles it and Shift picks a range; in select mode a plain
    /// click toggles it too. None of those opens the session (true). Out of select mode a plain click is left to open it
    /// (false).
    pub(super) fn pick_click(&mut self, id: &str, modifiers: Modifiers, cx: &mut Context<Self>) -> bool {
        let chord = if cfg!(target_os = "macos") {
            modifiers.platform
        } else {
            modifiers.control
        };
        let range = !chord && modifiers.shift;
        let selecting = self.sidebar.state(cx).filter.picked.mode;
        let order = if range {
            self.drawn_code_ids(self.sidebar.state(cx))
        } else {
            Vec::new()
        };
        let open = match &self.view {
            View::Code(open) if range => Some(open.id.clone()),
            _ => None,
        };
        let id = id.to_string();
        self.sidebar.edit(cx, move |sb, cx| {
            let picked = &mut sb.filter.picked;
            if range {
                picked.range(&id, &order, open.as_deref());
            } else if chord || selecting {
                picked.toggle(&id);
            } else {
                picked.ids.clear();
                picked.menu = None;
                picked.anchor = Some(id);
                return false;
            }
            cx.notify();
            true
        })
    }

    /// A session menu's Select: select mode, with that session picked.
    pub(super) fn start_select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.overlay.close_session_menu();
        self.session_anchor = None;
        let id = id.to_string();
        self.sidebar.edit(cx, move |sb, cx| {
            sb.filter.picked.start(&id);
            cx.notify();
        });
    }

    /// Whether the sidebar draws select mode. Picks whose sessions are all gone (deleted since, or another
    /// organization's) draw nothing.
    pub(super) fn selecting(&self, sb: &Sidebar) -> bool {
        let picked = &sb.filter.picked;
        picked.mode && (picked.ids.is_empty() || self.picked_count(sb) > 0)
    }

    /// Ctrl+A in select mode: every row shown picked.
    pub(super) fn pick_all_shown(&mut self, cx: &mut Context<Self>) {
        let shown = self.drawn_code_ids(self.sidebar.state(cx));
        self.sidebar.edit(cx, move |sb, cx| {
            sb.filter.picked.add_all(&shown);
            cx.notify();
        });
    }

    /// A group head's round check in select mode (a project, a section, "Snoozed", "Settled", "Archived"): it takes the
    /// count's place at the head's end, and picks every Code session of the group, folded or
    /// not, or lets go of them when all are picked. None out of select mode, or for a group with no Code session.
    pub(super) fn group_check(
        &self,
        sb: &Sidebar,
        key: &str,
        group: &str,
        ids: Vec<String>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.selecting(sb) || ids.is_empty() {
            return None;
        }
        let state = check_of(&sb.filter.picked, &ids);
        let tip = group_check_tip(state, ids.len(), group);
        let selector = format!("group-check-{key}");
        Some(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .child(round_check(state, palette))
                // The head folds on click and drags on a press: the check takes both for itself.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let ids = ids.clone();
                    this.sidebar.edit(cx, move |sb, cx| {
                        sb.filter.picked.flip_all(&ids);
                        cx.notify();
                    });
                }))
                .into_any_element(),
        )
    }

    /// The Code sessions of an aside group, in the order its rows are drawn (`render_aside_groups`).
    pub(super) fn aside_members(&self, group: crate::code::Aside, now: i64) -> Vec<&crate::code::CodeSession> {
        let open_id = match &self.view {
            View::Code(open) => Some(open.id.as_str()),
            _ => None,
        };
        self.projects
            .iter()
            .flat_map(|project| &project.sessions)
            .filter(|session| session.shown_aside(now, Some(session.id.as_str()) == open_id) == Some(group))
            .collect()
    }

    /// The rows of the groups under the projects that are open now: "Snoozed", "Settled", then "Archived", as drawn.
    fn open_history_ids(&self, sb: &Sidebar, now: i64) -> Vec<String> {
        let asides = [crate::code::Aside::Snoozed, crate::code::Aside::Settled]
            .into_iter()
            .filter(|group| sb.open_aside.contains(group))
            .flat_map(|group| self.aside_members(group, now))
            .map(|session| session.id.clone());
        let archived = sb
            .archived_open
            .then_some(&self.code_list.archived)
            .into_iter()
            .flatten()
            .map(|session| session.id.clone());
        asides.chain(archived).collect()
    }

    /// The head's check: every row shown picked, or none of them.
    fn flip_all_shown(&mut self, cx: &mut Context<Self>) {
        let shown = self.drawn_code_ids(self.sidebar.state(cx));
        self.sidebar.edit(cx, move |sb, cx| {
            sb.filter.picked.flip_all(&shown);
            cx.notify();
        });
    }

    /// How many picked sessions still exist.
    pub(super) fn picked_count(&self, sb: &Sidebar) -> usize {
        self.picked_sessions(sb).len()
    }

    /// The ids of the picked sessions that still exist, in no order.
    pub(super) fn picked_ids(&self, sb: &Sidebar) -> Vec<String> {
        self.picked_sessions(sb)
            .iter()
            .map(|session| session.id.clone())
            .collect()
    }

    /// The Code sessions in the order the sidebar draws them (folded projects' rows are not drawn, so never picked), then
    /// those of "Snoozed", "Settled" and "Archived" while each is open.
    pub(super) fn drawn_code_ids(&self, sb: &Sidebar) -> Vec<String> {
        let now = crate::code::now_ms();
        // The sessions with no project are in the default section, with the empty workspace's (`session_sections.rs`).
        let empty = self.projects.iter().find(|project| project.empty_workspace);
        if self.filtering(sb) {
            // A search draws the same repository groups, and folds nothing.
            let (loose, mut listed) = self.filter_kept_sessions(sb);
            if let Some(empty) = empty {
                listed.push((empty, loose));
            }
            let none = HashSet::new();
            return drawn_order(&self.groups.groups, listed, &none, &none, &none);
        }
        let listed = self
            .projects
            .iter()
            .map(|project| {
                // The open session stays in its project while it is on screen, as the sidebar keeps it.
                let active = project
                    .sessions
                    .iter()
                    .filter(|session| {
                        let open = self.session_open(session);
                        session.shown_aside(now, open).is_none()
                    })
                    .collect();
                (project, active)
            })
            .collect();
        // The groups under the projects follow them, each while it is open (`sidebar_history.rs`).
        let mut order = drawn_order(
            &self.groups.groups,
            listed,
            &sb.folded_projects,
            &sb.folded_sections,
            &sb.folded_parents,
        );
        order.extend(self.open_history_ids(sb, now));
        order
    }

    /// Esc in select mode: it closes the bar's menu, else leaves the filter's own Esc to the field when the field has
    /// focus (it empties, then closes), else ends select mode. Never while an overlay or a title field is open (Esc
    /// closes that first), and never for picks whose sessions are all gone: those end quietly.
    pub(super) fn picked_escape(&mut self, filter_focused: bool, cx: &mut Context<Self>) -> bool {
        let gone: Vec<String> = self
            .sidebar
            .state(cx)
            .filter
            .picked
            .ids
            .iter()
            .filter(|id| self.session_by_id(id).is_none())
            .cloned()
            .collect();
        let blocked = self.overlay.is_some() || self.rename.as_ref().is_some_and(|open| open.target.is_row());
        self.sidebar.edit(cx, move |sb, cx| {
            let picked = &mut sb.filter.picked;
            let mut dropped = false;
            for id in &gone {
                dropped |= picked.ids.remove(id);
            }
            if dropped && picked.ids.is_empty() {
                picked.clear();
                cx.notify();
                return false;
            }
            if !picked.mode || blocked {
                return false;
            }
            if picked.menu.is_some() {
                picked.menu = None;
            } else if filter_focused {
                return false;
            } else {
                picked.clear();
            }
            cx.notify();
            true
        })
    }

    /// The picked sessions that still exist (deleted since, or another organization's, drop out), in no order.
    fn picked_sessions(&self, sb: &Sidebar) -> Vec<&crate::code::CodeSession> {
        sb.filter
            .picked
            .ids
            .iter()
            .filter_map(|id| self.session_by_id(id))
            .collect()
    }

    /// Done: select mode ends and the picks go.
    fn clear_picked(&mut self, cx: &mut Context<Self>) {
        self.sidebar.edit(cx, |sb, cx| {
            sb.filter.picked.clear();
            cx.notify();
        });
    }

    /// Archive the picked sessions as a row's menu does (`archive.rs`): one notice, with one Undo for all of them.
    fn bulk_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.picked_ids(self.sidebar.state(cx));
        self.clear_picked(cx);
        self.archive_sessions(ids, window, cx);
    }

    /// Bring the picked sessions back from the archive, as a row's "Restore from the archive" does (`archive.rs`).
    fn bulk_restore(&mut self, cx: &mut Context<Self>) {
        let ids = self.picked_ids(self.sidebar.state(cx));
        self.clear_picked(cx);
        self.restore_sessions(ids, cx);
    }

    /// Settle the picked sessions as a row's menu does (`archive.rs`): their rows leave for "Settled".
    fn bulk_settle(&mut self, cx: &mut Context<Self>) {
        let ids = self.picked_ids(self.sidebar.state(cx));
        self.clear_picked(cx);
        self.settle_sessions(ids, cx);
    }

    /// Change the picked sessions through the runner a row's menu uses; read-only while the Nexus app holds them.
    fn bulk_update(&mut self, change: impl Fn(&mut UpdateArgs), cx: &mut Context<Self>) {
        let ids = self.picked_ids(self.sidebar.state(cx));
        match &self.runner {
            Some(runner) => {
                for id in ids {
                    let mut args = UpdateArgs {
                        thread_id: id,
                        ..UpdateArgs::default()
                    };
                    change(&mut args);
                    runner.update_session(args);
                }
                self.clear_picked(cx);
            }
            None => {
                self.refuse_read_only(cx);
                cx.notify();
            }
        }
    }

    /// Pin the picked sessions, or unpin them when every one is pinned already.
    fn bulk_pin(&mut self, cx: &mut Context<Self>) {
        let pin = !self
            .picked_sessions(self.sidebar.state(cx))
            .iter()
            .all(|session| session.pinned);
        self.bulk_update(move |args| args.pinned = Some(pin), cx);
    }

    /// Delete the picked sessions after the one confirmation, with no further question (`bulk_delete.rs`).
    fn bulk_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_session_menu();
        let ids = self.picked_ids(self.sidebar.state(cx));
        self.clear_picked(cx);
        self.delete_confirmed(ids, window, cx);
    }

    /// Select mode's head over the list: the three-state check for the rows shown, the count, and Done.
    pub(super) fn render_select_head(
        &self,
        sb: &Sidebar,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.selecting(sb) {
            return None;
        }
        let shown = self.drawn_code_ids(sb);
        let state = check_of(&sb.filter.picked, &shown);
        let count = self.picked_count(sb);
        let tip = if state == Check::All {
            tr("Clear the rows shown")
        } else {
            tr("Select every row shown")
        };
        Some(
            h_flex()
                .mx(px(8.))
                .mb(px(4.))
                .h(px(ROW))
                .pl(px(9.))
                .pr(px(4.))
                .gap(px(8.))
                .rounded(px(crate::tokens::radius::CONTROL))
                .bg(palette.raised)
                .text_size(px(ROW_TEXT))
                .child(
                    div()
                        .id("select-all")
                        .debug_selector(|| "select-all".into())
                        .p(px(2.))
                        .cursor_pointer()
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .child(round_check(state, palette))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.flip_all_shown(cx);
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.foreground)
                        .child(format!("{count} selected")),
                )
                .child(
                    div()
                        .id("select-done")
                        .debug_selector(|| "select-done".into())
                        .h(px(24.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .bg(palette.primary)
                        .text_color(palette.primary_foreground)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .active(|style| style.opacity(0.85))
                        .child(tr("Done"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.clear_picked(cx);
                        })),
                )
                .into_any_element(),
        )
    }

    /// The bar under the list in select mode: the count (with the picks the filter hides), Archive, Settle, Snooze and
    /// More (Pin, Delete). With nothing picked its actions rest.
    pub(super) fn render_bulk_bar(&self, sb: &Sidebar, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.selecting(sb) {
            return None;
        }
        let picked = self.picked_sessions(sb);
        let count = picked.len();
        let menu = sb.filter.picked.menu;
        let hidden_by_filter = if self.filtering(sb) {
            let shown = self.drawn_code_ids(sb);
            hidden(&sb.filter.picked, &shown, |id| self.session_by_id(id).is_some())
        } else {
            0
        };
        let all_pinned = count > 0 && picked.iter().all(|session| session.pinned);
        // Every pick archived: Archive becomes Restore, and Settle and Snooze rest until they are back.
        let archived = archived_picks(
            picked.iter().map(|session| session.id.as_str()),
            self.code_list.archived.iter().map(|session| session.id.as_str()),
        );
        let running = picked
            .iter()
            .filter(|session| self.session_mark(session, cx) == crate::code::Status::Running)
            .count();
        // Icon buttons with a tooltip: the count keeps the room in a 240px bar. Each fills the bar's height less its
        // inset, so its corner sits concentric in the bar's (`bar_button_radius`).
        let button = |id: &'static str, icon: Lucide, label: SharedString, open: bool, rests: bool| {
            let rests = rests || count == 0;
            div()
                .id(id)
                .debug_selector(move || id.into())
                .size(px(BAR_HEIGHT - 2. * BAR_INSET))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(bar_button_radius()))
                .when(open, |button| button.bg(palette.selected))
                .when(rests, |button| button.opacity(0.4))
                .when(!rests, |button| {
                    button
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.selected))
                        .active(|style| style.opacity(0.8))
                })
                .when(menu.is_none(), |button| {
                    button.tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                })
                .child(glyph(icon, palette.icon).size(px(15.)))
        };
        // A menu button opens on mouse down, and only while the menu is as it was drawn (`MenuTrigger`).
        let opener = |which: BulkMenu| {
            sb.on(move |sb, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let picked = &mut sb.filter.picked;
                if picked.menu == menu {
                    picked.menu = if menu == Some(which) { None } else { Some(which) };
                    cx.notify();
                }
            })
        };
        let item = |key: &'static str, icon: Option<Lucide>, label: SharedString, danger: bool| {
            h_flex()
                .id(key)
                .debug_selector(move || key.into())
                .h(px(30.))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .when(danger, |item| item.text_color(palette.destructive))
                .children(
                    icon.map(|icon| glyph(icon, if danger { palette.destructive } else { palette.icon }).size(px(16.))),
                )
                .child(div().flex_1().truncate().child(label))
        };
        let local = chrono::Local::now();
        let body = match menu {
            Some(BulkMenu::Snooze) => Some(
                bulk_menu_box(BulkMenu::Snooze, palette).children(snooze::presets(local).into_iter().enumerate().map(
                    |(index, (label, at))| {
                        h_flex()
                            .id(SharedString::from(format!("bulk-snooze-{index}")))
                            .h(px(30.))
                            .px(px(8.))
                            .gap(px(8.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .hover(|style| menu_item_hover(style, palette))
                            .child(div().flex_1().child(label))
                            .child(hint(snooze::wake_text(at, local), palette))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.bulk_update(|args| args.snoozed_until = Some(at), cx);
                            }))
                    },
                )),
            ),
            Some(BulkMenu::More) => Some(
                bulk_menu_box(BulkMenu::More, palette)
                    .child(
                        item(
                            "bulk-pin",
                            Some(Lucide::Pin),
                            if all_pinned { tr("Unpin") } else { tr("Pin") },
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.bulk_pin(cx);
                        })),
                    )
                    .child(div().h(px(1.)).mx(px(4.)).my(px(3.)).bg(palette.menu_ring()))
                    .child(
                        item(
                            "bulk-delete",
                            Some(Lucide::Trash),
                            format!("Delete {count}…").into(),
                            true,
                        )
                        .on_click(sb.on(|sb, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            sb.filter.picked.menu = Some(BulkMenu::Delete);
                            cx.notify();
                        })),
                    ),
            ),
            Some(BulkMenu::Delete) => Some({
                // Confirming deletes them all, worktrees and uncommitted changes too: nothing asks again.
                let worktrees = picked.iter().filter(|session| session.has_worktree).count();
                let machines = picked
                    .iter()
                    .filter_map(|session| self.cloud_machine_for(&session.id))
                    .collect::<std::collections::HashSet<_>>()
                    .len();
                let (what, worktrees) = super::bulk_delete::confirm_lines(count, worktrees, machines);
                let line = |text: String| div().px(px(8.)).pb(px(6.)).text_color(palette.muted).child(text);
                bulk_menu_box(BulkMenu::Delete, palette)
                    .child(
                        div()
                            .px(px(8.))
                            .pt(px(6.))
                            .pb(px(2.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.foreground)
                            .child(if count == 1 {
                                tr("Delete 1 session?")
                            } else {
                                format!("Delete {count} sessions?").into()
                            }),
                    )
                    .child(line(what))
                    .children(worktrees.map(line))
                    .when(running > 0, |body| {
                        body.child(
                            div()
                                .px(px(8.))
                                .pb(px(6.))
                                .text_color(palette.muted)
                                .child(if running == 1 {
                                    tr("1 is running and will be stopped.")
                                } else {
                                    format!("{running} are running and will be stopped.").into()
                                }),
                        )
                    })
                    .child(
                        h_flex()
                            .px(px(4.))
                            .pb(px(4.))
                            .gap(px(6.))
                            .justify_end()
                            .child(
                                item("bulk-archive-instead", None, tr("Archive instead"), false).on_click(cx.listener(
                                    |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.bulk_archive(window, cx);
                                    },
                                )),
                            )
                            .child(
                                item("bulk-delete-it", None, format!("Delete {count}").into(), true).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.bulk_delete(window, cx);
                                    }),
                                ),
                            ),
                    )
            }),
            None => None,
        };
        let popup = body.map(|body| {
            let body = body
                .text_size(px(ROW_TEXT))
                .on_mouse_down_out(sb.on(|sb, _: &MouseDownEvent, _, cx| {
                    sb.filter.picked.menu = None;
                    cx.notify();
                }));
            div().absolute().bottom(px(40.)).right_0().child(
                deferred(
                    anchored()
                        .anchor(Anchor::BottomRight)
                        .offset(point(px(0.), px(-2.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(body),
                )
                .with_priority(1),
            )
        });
        let note: SharedString = if hidden_by_filter > 0 {
            format!("{hidden_by_filter} hidden by the filter").into()
        } else if archived == ArchivedPicks::Whole {
            tr("All in Archived")
        } else {
            tr("Esc to leave")
        };
        let active = count > 0;
        let restoring = archived != ArchivedPicks::NotAll;
        // Archive, or Restore when every pick is archived already.
        let archive = if restoring {
            button(
                "bulk-restore",
                Lucide::ArchiveRestore,
                tr("Restore from the archive"),
                false,
                false,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.bulk_restore(cx);
            }))
        } else {
            button("bulk-archive", Lucide::Archive, tr("Archive"), false, false).when(active, |button| {
                button.on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.bulk_archive(window, cx);
                }))
            })
        };
        // The bar is docked: a hairline ends the list over it, so a row the list clips stops on the line, not on the
        // bar's corners. The bar's 1px ring is drawn inside it, so the padding is the inset less the ring.
        Some(
            v_flex()
                .p(px(8.))
                .border_t_1()
                .border_color(palette.border)
                .child(
                    h_flex()
                        .id("bulk-bar")
                        .debug_selector(|| "bulk-bar".into())
                        .relative()
                        .h(px(BAR_HEIGHT))
                        .p(px(BAR_INSET - 1.))
                        .pl(px(BAR_TEXT_INSET - 1.))
                        .rounded(px(crate::tokens::radius::CARD))
                        .bg(palette.raised)
                        .border_1()
                        .border_color(palette.menu_ring())
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(palette.foreground)
                                        .child(format!("{count} selected")),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(palette.muted)
                                        .child(note),
                                ),
                        )
                        .child(archive)
                        .child(
                            button("bulk-settle", Lucide::CircleCheck, tr("Settle"), false, restoring).when(
                                active && !restoring,
                                |button| {
                                    button.on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.bulk_settle(cx);
                                    }))
                                },
                            ),
                        )
                        .child(
                            button(
                                "bulk-snooze",
                                Lucide::AlarmClock,
                                tr("Snooze"),
                                menu == Some(BulkMenu::Snooze),
                                restoring,
                            )
                            .when(active && !restoring, |button| {
                                button.on_mouse_down(MouseButton::Left, opener(BulkMenu::Snooze))
                            }),
                        )
                        .child(
                            button(
                                "bulk-more",
                                Lucide::Ellipsis,
                                tr("More"),
                                matches!(menu, Some(BulkMenu::More | BulkMenu::Delete)),
                                false,
                            )
                            .when(active, |button| {
                                button.on_mouse_down(MouseButton::Left, opener(BulkMenu::More))
                            }),
                        )
                        .children(popup),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
#[path = "sidebar_select_tests.rs"]
mod ui_tests;

#[cfg(test)]
mod tests {
    use super::{Picked, bar_button_radius, drawn_order};

    #[test]
    fn a_bar_button_s_corner_is_on_the_radius_scale() {
        assert_eq!(bar_button_radius(), crate::tokens::radius::CONTROL);
    }

    #[test]
    fn a_group_check_s_tip_says_what_a_click_does() {
        use super::{Check, group_check_tip};
        assert_eq!(
            group_check_tip(Check::Empty, 14, "Archived"),
            "Select all 14 in Archived"
        );
        assert_eq!(
            group_check_tip(Check::Some, 14, "Archived"),
            "Select all 14 in Archived"
        );
        assert_eq!(group_check_tip(Check::Empty, 1, "nexus"), "Select the session in nexus");
        assert_eq!(group_check_tip(Check::All, 14, "Archived"), "Clear Archived");
    }

    #[test]
    fn restore_needs_every_pick_archived_and_all_in_archived_needs_every_one() {
        use super::{ArchivedPicks, archived_picks};
        let read = |picked: &[&'static str], archived: &[&'static str]| {
            archived_picks(picked.iter().copied(), archived.iter().copied())
        };
        assert_eq!(read(&[], &["x"]), ArchivedPicks::NotAll);
        assert_eq!(read(&["a", "x"], &["x", "y"]), ArchivedPicks::NotAll);
        assert_eq!(read(&["x"], &["x", "y"]), ArchivedPicks::All);
        assert_eq!(read(&["y", "x"], &["x", "y"]), ArchivedPicks::Whole);
    }
    use crate::code::{CodeProject, CodeSession};
    use crate::project_groups::Groups;
    use std::collections::HashSet;

    fn project(id: &str, machine: Option<&str>) -> CodeProject {
        CodeProject {
            id: id.into(),
            name: "nexus".into(),
            branch: Some("main".into()),
            pinned: false,
            remotes: vec!["https://github.com/acme/nexus".into()],
            sessions: Vec::new(),
            machine: machine.map(String::from),
            added_at: 0,
            empty_workspace: false,
        }
    }

    /// A session the person last wrote to at `at`.
    fn session(id: &str, project: &str, at: i64) -> CodeSession {
        let thread: nexus_workbench::event::ThreadSummary = serde_json::from_value(serde_json::json!({
            "id": id, "projectId": project, "title": id, "agent": "claude", "model": null,
            "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
            "contextTokens": null, "contextWindow": null, "createdAt": 0, "updatedAt": at, "actedAt": at,
            "archived": false,
        }))
        .expect("thread");
        CodeSession::of(thread)
    }

    #[test]
    fn a_shift_click_never_reaches_a_folded_repository_s_cloud_copy() {
        let (local, cloud, other) = (project("local", None), project("cloud", Some("m1")), {
            let mut other = project("other", None);
            other.remotes = vec!["https://github.com/acme/other".into()];
            other
        });
        let (a, b) = (session("a", "local", 1), session("b", "cloud", 2));
        let c = session("c", "other", 3);
        let listed = || vec![(&cloud, vec![&b]), (&local, vec![&a]), (&other, vec![&c])];
        // Unfolded, the group draws its copies' sessions together, latest first.
        let none = Groups::default();
        let open = HashSet::new();
        assert_eq!(drawn_order(&none, listed(), &open, &open, &open), ["b", "a", "c"]);
        // Folded by its lead (the local copy), neither copy's sessions are drawn, so a range can't pick them.
        let folded = HashSet::from(["local".to_string()]);
        assert_eq!(drawn_order(&none, listed(), &folded, &open, &open), ["c"]);
        let mut picked = Picked::default();
        picked.range("c", &drawn_order(&none, listed(), &folded, &open, &open), Some("b"));
        assert_eq!(sorted(&picked), ["c"]);
    }

    #[test]
    fn a_range_follows_the_groups_whatever_the_store_order() {
        let (cloud, local) = (project("x-cloud", Some("m1")), project("x-local", None));
        let mut other = project("y", None);
        other.remotes = vec!["https://github.com/acme/other".into()];
        let (a, b, c) = (
            session("a", "x-cloud", 3),
            session("b", "y", 2),
            session("c", "x-local", 1),
        );
        // Store order: X's cloud copy, Y, X's local copy. The sidebar draws X (both copies), then Y.
        let listed = vec![(&cloud, vec![&a]), (&other, vec![&b]), (&local, vec![&c])];
        let none = HashSet::new();
        let order = drawn_order(&Groups::default(), listed, &none, &none, &none);
        assert_eq!(order, ["a", "c", "b"]);
        // From X's first row to its last: Y stays out.
        let mut picked = Picked::default();
        picked.range("a", &order, None);
        picked.range("c", &order, None);
        assert_eq!(sorted(&picked), ["a", "c"]);
    }

    #[test]
    fn a_range_starts_with_the_sections_over_the_projects() {
        let x = project("x", None);
        let mut y = project("y", None);
        y.remotes = vec!["https://github.com/acme/other".into()];
        let (a, b, c) = (session("a", "x", 3), session("b", "y", 2), session("c", "x", 1));
        let mut groups = Groups::default();
        let week = groups.add_section("Release week", 1);
        groups.file_in_section("c", Some(&week));
        let listed = vec![(&x, vec![&a, &c]), (&y, vec![&b])];
        // A folded project does not hide a section's row; a folded section does.
        let folded = HashSet::from(["x".to_string()]);
        let none = HashSet::new();
        assert_eq!(drawn_order(&groups, listed.clone(), &folded, &none, &none), ["c", "b"]);
        let sections = HashSet::from([week]);
        assert_eq!(drawn_order(&groups, listed, &none, &sections, &none), ["a", "b"]);
    }

    #[test]
    fn a_range_skips_the_subsessions_under_a_folded_parent() {
        let x = project("x", None);
        let (lead, mut child, other) = (
            session("lead", "x", 3),
            session("child", "x", 2),
            session("other", "x", 1),
        );
        child.parent = Some("lead".into());
        let listed = || vec![(&x, vec![&lead, &child, &other])];
        let none = HashSet::new();
        assert_eq!(
            drawn_order(&Groups::default(), listed(), &none, &none, &none),
            ["lead", "child", "other"]
        );
        let folded = HashSet::from(["lead".to_string()]);
        assert_eq!(
            drawn_order(&Groups::default(), listed(), &none, &none, &folded),
            ["lead", "other"]
        );
    }

    fn sorted(picked: &Picked) -> Vec<&str> {
        let mut ids: Vec<&str> = picked.ids.iter().map(String::as_str).collect();
        ids.sort();
        ids
    }
}
