//! Several Code sessions picked in the sidebar at once, in a select mode with its own look.
//!
//! A session's ⋯ menu starts it with **Select** (that session picked); Ctrl-click (Cmd on a Mac) and Shift-click start
//! it too, with the row or the range from the last one clicked. In select mode every session row shows a round check
//! in its indent, a plain click picks or lets go of a row instead of opening it, the places above the list fade, and a
//! head over the list holds a three-state check (every row shown, some, none), the count and **Done**. A bar under the
//! list offers Archive, Settle, Snooze and More (Pin, Delete); Delete asks first, the rest have Undo or are undone by
//! hand. Find (`sidebar_filter.rs`) narrows the list meanwhile: picks it hides stay picked, and the bar counts them.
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

/// The bar's height, and how far its buttons sit from its edge on every side (the 1px ring included).
const BAR_HEIGHT: f32 = 40.;
const BAR_INSET: f32 = 4.;
/// Where the count starts: the budget card's inset, the card the bar takes the place of.
const BAR_TEXT_INSET: f32 = 12.;

/// A bar button's corner: the bar's less the inset, so the two curves are concentric (`ui/tokens.rs`).
fn bar_button_radius() -> f32 {
    crate::tokens::radius::CARD - BAR_INSET
}

/// Which of the bar's menus is open: the Snooze presets, More, or More's Delete confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BulkMenu {
    Snooze,
    More,
    Delete,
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

/// The picked sessions, where the next Shift-click's range starts, and whether the sidebar is in select mode.
#[derive(Default)]
pub(super) struct Picked {
    ids: HashSet<String>,
    anchor: Option<String>,
    /// Select mode: checks on every row, a click picks. On from Select, Ctrl-click or Shift-click until Done or Esc.
    mode: bool,
    /// The bar's open menu.
    menu: Option<BulkMenu>,
}

impl Picked {
    pub fn has(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    /// Ends select mode and lets go of every picked row: Done, Esc, an action, or a drag that carried them
    /// (`session_drag.rs`).
    pub fn clear(&mut self) {
        self.ids.clear();
        self.menu = None;
        self.mode = false;
    }

    /// Select mode with only `id` picked: a session menu's Select.
    fn start(&mut self, id: &str) {
        self.ids = HashSet::from([id.to_string()]);
        self.anchor = Some(id.to_string());
        self.menu = None;
        self.mode = true;
    }

    fn toggle(&mut self, id: &str) {
        if !self.ids.remove(id) {
            self.ids.insert(id.to_string());
        }
        self.anchor = Some(id.to_string());
        self.menu = None;
        self.mode = true;
    }

    /// Every row of `order` from the anchor (or `fallback`, the open session) to `id`, both ends in, whichever way
    /// round. With neither drawn, only `id`. The anchor stays, so the range can be redrawn.
    fn range(&mut self, id: &str, order: &[String], fallback: Option<&str>) {
        let drawn = |candidate: &str| order.iter().position(|row| row == candidate);
        let from = self
            .anchor
            .as_deref()
            .and_then(drawn)
            .or_else(|| fallback.and_then(drawn));
        match (from, drawn(id)) {
            (Some(from), Some(to)) => {
                self.ids = order[from.min(to)..=from.max(to)].iter().cloned().collect();
                self.anchor = Some(order[from].clone());
            }
            _ => {
                self.ids = HashSet::from([id.to_string()]);
                self.anchor = Some(id.to_string());
            }
        }
        self.menu = None;
        self.mode = true;
    }

    /// Picks every row of `shown`, keeping the picks the list does not show (Ctrl+A).
    fn add_all(&mut self, shown: &[String]) {
        self.ids.extend(shown.iter().cloned());
        self.menu = None;
        self.mode = true;
    }

    /// The head's check: picks every row shown, or lets go of them when all of them are picked already. Picks the
    /// list does not show are left as they are.
    fn flip_all(&mut self, shown: &[String]) {
        if shown.iter().all(|id| self.ids.contains(id)) {
            for id in shown {
                self.ids.remove(id);
            }
        } else {
            self.ids.extend(shown.iter().cloned());
        }
        self.menu = None;
        self.mode = true;
    }
}

/// How many of the rows shown are picked, as the head's check draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Check {
    Empty,
    Some,
    All,
}

/// The head's check for `shown`, the rows the list draws now. No rows shown draws it empty.
pub(super) fn check_of(picked: &Picked, shown: &[String]) -> Check {
    let on = shown.iter().filter(|id| picked.has(id)).count();
    if on == 0 {
        Check::Empty
    } else if on == shown.len() {
        Check::All
    } else {
        Check::Some
    }
}

/// The picks the list does not show, among the sessions that still exist.
fn hidden(picked: &Picked, shown: &[String], exists: impl Fn(&str) -> bool) -> usize {
    picked.ids.iter().filter(|id| exists(id) && !shown.contains(id)).count()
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

    /// The Code sessions in the order the sidebar draws them (folded projects' rows are not drawn, so never picked).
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
                        let open = matches!(&self.view, View::Code(open) if open.id == session.id);
                        session.shown_aside(now, open).is_none()
                    })
                    .collect();
                (project, active)
            })
            .collect();
        drawn_order(
            &self.groups.groups,
            listed,
            &sb.folded_projects,
            &sb.folded_sections,
            &sb.folded_parents,
        )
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

    /// Delete the picked sessions, as a row's Delete does each one (a cloud session goes with its machine).
    fn bulk_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.picked_ids(self.sidebar.state(cx));
        self.clear_picked(cx);
        for id in ids {
            self.delete_session(id, window, cx);
        }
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
        let running = picked
            .iter()
            .filter(|session| self.session_mark(session, cx) == crate::code::Status::Running)
            .count();
        // Icon buttons with a tooltip: the count keeps the room in a 240px bar. Each fills the bar's height less its
        // inset, so its corner sits concentric in the bar's (`bar_button_radius`).
        let button = |id: &'static str, icon: Lucide, label: SharedString, open: bool| {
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
                .when(count == 0, |button| button.opacity(0.4))
                .when(count > 0, |button| {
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
            Some(BulkMenu::Delete) => Some(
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
                    .child(div().px(px(8.)).pb(px(6.)).text_color(palette.muted).child(tr(
                        "The sessions and their history go away for everyone. Branches and pull requests \
                                 stay on GitHub.",
                    )))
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
                    ),
            ),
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
        } else {
            tr("Esc to leave")
        };
        let active = count > 0;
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
                        .child(
                            button("bulk-archive", Lucide::Archive, tr("Archive"), false).when(active, |button| {
                                button.on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.bulk_archive(window, cx);
                                }))
                            }),
                        )
                        .child(
                            button("bulk-settle", Lucide::CircleCheck, tr("Settle"), false).when(active, |button| {
                                button.on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.bulk_settle(cx);
                                }))
                            }),
                        )
                        .child(
                            button(
                                "bulk-snooze",
                                Lucide::AlarmClock,
                                tr("Snooze"),
                                menu == Some(BulkMenu::Snooze),
                            )
                            .when(active, |button| {
                                button.on_mouse_down(MouseButton::Left, opener(BulkMenu::Snooze))
                            }),
                        )
                        .child(
                            button(
                                "bulk-more",
                                Lucide::Ellipsis,
                                tr("More"),
                                matches!(menu, Some(BulkMenu::More | BulkMenu::Delete)),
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
    use super::{Check, Picked, bar_button_radius, check_of, drawn_order, hidden};

    #[test]
    fn a_bar_button_s_corner_is_on_the_radius_scale() {
        assert_eq!(bar_button_radius(), crate::tokens::radius::CONTROL);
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

    fn order() -> Vec<String> {
        ["a", "b", "c", "d", "e"].map(String::from).to_vec()
    }

    fn sorted(picked: &Picked) -> Vec<&str> {
        let mut ids: Vec<&str> = picked.ids.iter().map(String::as_str).collect();
        ids.sort();
        ids
    }

    #[test]
    fn toggles_one_row_in_and_out() {
        let mut picked = Picked::default();
        picked.toggle("b");
        picked.toggle("d");
        assert_eq!(sorted(&picked), ["b", "d"]);
        picked.toggle("b");
        assert_eq!(sorted(&picked), ["d"]);
    }

    #[test]
    fn ranges_either_way_round_and_redraws_from_the_anchor() {
        let mut picked = Picked::default();
        picked.toggle("b");
        picked.range("d", &order(), None);
        assert_eq!(sorted(&picked), ["b", "c", "d"]);
        picked.range("a", &order(), None);
        assert_eq!(sorted(&picked), ["a", "b"]);
    }

    #[test]
    fn range_without_an_anchor_starts_at_the_open_session_else_picks_one() {
        let mut picked = Picked::default();
        picked.range("c", &order(), Some("a"));
        assert_eq!(sorted(&picked), ["a", "b", "c"]);
        let mut picked = Picked::default();
        picked.range("c", &order(), None);
        assert_eq!(sorted(&picked), ["c"]);
        let mut picked = Picked::default();
        picked.anchor = Some("gone".into());
        picked.range("b", &order(), Some("d"));
        assert_eq!(sorted(&picked), ["b", "c", "d"]);
    }

    #[test]
    fn select_starts_the_mode_with_one_row_and_clear_ends_it() {
        let mut picked = Picked::default();
        picked.toggle("a");
        picked.start("c");
        assert!(picked.mode);
        assert_eq!(sorted(&picked), ["c"]);
        // Letting go of the last row keeps the mode: the person is still choosing.
        picked.toggle("c");
        assert!(picked.mode);
        assert!(sorted(&picked).is_empty());
        picked.clear();
        assert!(!picked.mode);
    }

    #[test]
    fn the_head_check_flips_only_the_rows_shown() {
        let shown = ["a", "b", "c"].map(String::from).to_vec();
        let mut picked = Picked::default();
        picked.start("z");
        assert_eq!(check_of(&picked, &shown), Check::Empty);
        picked.toggle("b");
        assert_eq!(check_of(&picked, &shown), Check::Some);
        picked.flip_all(&shown);
        assert_eq!(check_of(&picked, &shown), Check::All);
        // A pick the filter hides stays through both flips.
        assert_eq!(sorted(&picked), ["a", "b", "c", "z"]);
        picked.flip_all(&shown);
        assert_eq!(sorted(&picked), ["z"]);
        assert_eq!(check_of(&picked, &[]), Check::Empty);
    }

    #[test]
    fn counts_the_existing_picks_the_list_does_not_show() {
        let shown = ["a", "b"].map(String::from).to_vec();
        let mut picked = Picked::default();
        picked.add_all(&shown);
        picked.toggle("c");
        picked.toggle("gone");
        assert_eq!(hidden(&picked, &shown, |id| id != "gone"), 1);
    }
}
