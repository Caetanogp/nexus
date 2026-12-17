//! A Code session's row in the sidebar and its menu, as the Nexus app has them (`workbench/sidebar-menu.tsx`,
//! `snooze-menu.tsx`): a "…" on hover (or a right-click) opens Pin, Rename, Fork, Archive and Delete, then Snooze, Settle, Keep in
//! list, Copy branch name and the rest. Rename edits the title in place. Snoozed and settled sessions leave their project for
//! the folded "Snoozed" and "Settled" groups under the projects (`workbench/snooze.ts`).

pub(crate) use crate::pull_badge::{pull_color, pull_icon};
use crate::workspace::MenuTrigger;
use crate::workspace::menu_item_hover;
use crate::workspace::overlay::{Overlay, OverlaySlot};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::api::UpdateArgs;

use super::cloud_ending::Ending;
use super::code_dock::menu_box;
use super::rename_form::{RenameEvent, RenameForm, RenameSlot, RenameTarget};
use super::row_exit;
use super::session_menu_offer::MenuPlace;
use super::sidebar::Sidebar;
use super::sidebar::{ROW, ROW_TEXT, hint, small_button, thread_row_marked};
use super::sidebar_machines::RowKind;
use super::{View, Workspace, glyph};
use crate::cloud::words::End;
use crate::code::{self, Aside, CodeSession};
use crate::i18n::tr;
use crate::motion;
use crate::palette::Palette;
use crate::snooze;

/// One retained handle keeps the original More button focusable after its dialog closes.
pub(super) struct SessionAnchor {
    id: String,
    in_title: bool,
    place: Option<super::Place>,
    handle: FocusHandle,
}

/// The session whose menu is open, and which of its pages shows.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SessionMenu {
    pub id: String,
    pub page: MenuPage,
    /// Opened from the open session's top bar, not its row: it holds that session's own actions too.
    pub in_title: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum MenuPage {
    Main,
    Export,
    Snooze,
    Fork,
    RestartOrchestration,
    MoveWorktree,
    SnoozeCustom,
    /// Keep awake for this session: Follow settings, For any of its work, or Never.
    KeepAwake,
    /// "Delete “<title>”?" with what goes and what stays, and Cancel and Delete.
    Delete,
    /// The session's own project ("No section"), then the sections, then New section (`section_pick.rs`).
    MoveToSection,
    /// Where the session runs, checked, and "New session on …" each other machine (`move_menu.rs`). From the title's
    /// Move to… and the Cloud panel's.
    MoveMachine,
}

/// The delete confirmation's line under its heading (canon `session_menu` delete dialog). A cloud session goes with its
/// machine (`cloud_view.rs`).
fn delete_body(cloud: bool) -> SharedString {
    if cloud {
        tr(
            "The session, its history and its cloud machine go away for everyone. Its branch and pull request stay on GitHub.",
        )
    } else {
        "The session and its history go away for everyone. Its branch and pull request stay on GitHub.".into()
    }
}

fn delete_title(title: &str) -> String {
    format!("Delete \u{201c}{title}\u{201d}?")
}

/// The custom snooze form owns its input and its subscription while it is open.
pub(super) struct CustomSnooze {
    pub input: Entity<InputState>,
    _subscription: Subscription,
}

impl Workspace {
    fn return_session_to_list(&mut self, id: &str, aside: Aside, cx: &mut Context<Self>) {
        self.change_session(
            UpdateArgs {
                thread_id: id.to_string(),
                snoozed_until: (aside == Aside::Snoozed).then_some(0),
                keep_listed: (aside == Aside::Settled).then_some(true),
                ..UpdateArgs::default()
            },
            cx,
        );
    }

    /// "Detach to top level" on a subsession's row: the row moves to the top of its project. The session keeps its
    /// parent: it still reports to it and stops with it (`session_tree::detach`).
    fn detach_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_session_menu();
        super::session_tree::detach(id);
        self.restore_session_anchor(window, cx);
        cx.notify();
    }

    /// Where session `session` runs, for its menu's rows (`session_menu_offer::offer`).
    fn menu_place(&self, session: &CodeSession) -> MenuPlace {
        let Some(machine) = session.machine.as_deref() else {
            return MenuPlace::Here;
        };
        match self.cloud_machines.iter().find(|cloud| cloud.id == machine) {
            Some(cloud) => MenuPlace::Cloud {
                read: self.session_by_id(&session.id).is_some(),
                thread_known: cloud.info.thread_id.is_some(),
            },
            None => MenuPlace::Server,
        }
    }

    /// Cloud session `id` as its menu draws it while its machine was not read: from what Gateway keeps. None once it
    /// is read, or when no cloud machine holds it.
    pub(super) fn cloud_stand_in(&self, id: &str) -> Option<CodeSession> {
        if self.session_by_id(id).is_some() {
            return None;
        }
        let machine = self.cloud_machine_of_session(id)?;
        super::session_menu_offer::cloud_stand_in(id, machine, &super::sidebar_machines::cloud_title(machine))
    }

    /// The id session `id` has on its machine, for a change to it and for its history: a cloud session not read yet may
    /// be known by Gateway's id (`cs_…`), and its machine knows only its own (`t_…`, [`Self::machine_thread`]). Until the
    /// machines route that one, [`Self::by_gateway_id`] holds its reads and sends, so none goes to this computer.
    pub(super) fn change_target(&self, id: &str) -> String {
        if self.session_by_id(id).is_some() {
            return id.to_string();
        }
        self.cloud_machine_of_session(id)
            .and_then(|machine| self.machine_thread(machine))
            .unwrap_or(id)
            .to_string()
    }

    pub(super) fn remember_session_anchor(&mut self, id: &str, in_title: bool, cx: &mut Context<Self>) {
        self.session_anchor = Some(SessionAnchor {
            id: id.into(),
            in_title,
            place: self.journal.current().cloned(),
            handle: cx.focus_handle(),
        });
    }

    pub(super) fn session_anchor_handle(&self, id: &str, in_title: bool) -> Option<&FocusHandle> {
        self.session_anchor
            .as_ref()
            .filter(|anchor| anchor.id == id && anchor.in_title == in_title)
            .map(|anchor| &anchor.handle)
    }

    /// Move the focus to the remembered anchor, so the menu that opens from it returns the focus there.
    pub(super) fn focus_session_anchor(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(anchor) = &self.session_anchor {
            window.focus(&anchor.handle, cx);
        }
    }

    pub(super) fn restore_session_anchor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(anchor) = &self.session_anchor else { return };
        let same_place = anchor.place.as_ref() == self.journal.current();
        // A cloud session not read yet has its row too (`sidebar_machines.rs`).
        let listed = self.session_by_id(&anchor.id).is_some() || self.cloud_machine_of_session(&anchor.id).is_some();
        let connected = listed
            && if anchor.in_title {
                matches!(&self.view, View::Code(view) if view.id == anchor.id)
            } else {
                self.sidebar.open
            };
        if same_place && connected {
            window.focus(&anchor.handle, cx);
        } else {
            self.session_anchor = None;
        }
    }

    fn begin_custom_snooze(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(
                nexus_workbench::snooze::custom_default(chrono::Local::now()),
                window,
                cx,
            );
            state
        });
        let subscription = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                if let Some(at) = nexus_workbench::snooze::custom_time(&input.read(cx).value(), chrono::Local::now())
                    && let Some(menu) = this.overlay.session_menu()
                    && menu.page == MenuPage::SnoozeCustom
                {
                    let thread_id = menu.id.clone();
                    this.custom_snooze = None;
                    this.change_session(
                        UpdateArgs {
                            thread_id,
                            snoozed_until: Some(at),
                            ..UpdateArgs::default()
                        },
                        cx,
                    );
                }
            }
            cx.notify();
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        self.custom_snooze = Some(CustomSnooze {
            input,
            _subscription: subscription,
        });
        self.set_menu_page(MenuPage::SnoozeCustom, cx);
    }

    /// A Code session's row: its title, then its pull request's icon and its state at the right; "…" takes the state's
    /// place on hover (canon `session_row`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_session_row(
        &self,
        sb: &Sidebar,
        session: &CodeSession,
        aside: Option<Aside>,
        now: i64,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let family = super::session_tree::Family::default();
        self.render_session_row_at(sb, session, 0, family, aside, now, palette, window, cx)
    }

    /// A session's row at `depth` in its project's tree: a top one's title sits under the project's name, a linked one's
    /// 16px further in (`sidebar::SESSION_INDENT`, `sidebar::CHILD_INDENT`). Every row shows its agent's mark unless
    /// Settings › Appearance's "Agent logos" is off; a handed-off one says under its title which agent it came from. A
    /// parent's row (`family`) has the caret that folds its subsessions after its title, then their count, and the
    /// needs-you mark of any subsession under it that waits on the person (board P2, canon `session_row`
    /// "parent-chevron").
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_session_row_at(
        &self,
        sb: &Sidebar,
        session: &CodeSession,
        depth: usize,
        family: super::session_tree::Family,
        aside: Option<Aside>,
        now: i64,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let indent = if depth > 0 {
            super::sidebar::CHILD_INDENT
        } else {
            super::sidebar::SESSION_INDENT
        };
        if let Some(row) = self.render_rename_row(&session.id, indent, palette, cx) {
            return row;
        }
        let selected = self.session_open(session);
        // A cloud session's row draws before its machine is read (`sidebar_machines.rs`).
        let kind = self.row_kind(session);
        let has_menu = matches!(kind, RowKind::Listed | RowKind::Unread);
        // Deleted: the row leaves, or comes back when the delete failed (`row_exit.rs`).
        let exit = sb
            .row_exits
            .frame(&session.id, std::time::Instant::now(), cx.reduce_motion());
        let menu_open = self
            .overlay
            .session_menu()
            .as_ref()
            .is_some_and(|menu| menu.id == session.id && !menu.in_title);
        let clicked = session.id.clone();
        let more = {
            let id = session.id.clone();
            small_button(
                SharedString::from(format!("session-more-{}", session.id)),
                Lucide::Ellipsis,
                palette,
            )
            .menu_trigger(
                menu_open,
                cx,
                {
                    let id = id.clone();
                    move |this| {
                        this.overlay
                            .session_menu()
                            .as_ref()
                            .is_some_and(|menu| menu.id == id && !menu.in_title)
                    }
                },
                move |this, window, cx| this.toggle_session_menu(&id, false, window, cx),
            )
            .debug_selector({
                let selector = format!("session-more-{}", session.id);
                move || selector
            })
        };
        // The return button is a tab stop: kept across frames, so its focus opens the actions too.
        let return_focus = aside.map(|_| {
            window
                .use_keyed_state(
                    SharedString::from(format!("session-return-focus-{}", session.id)),
                    cx,
                    |_, cx| cx.focus_handle().tab_stop(true),
                )
                .read(cx)
                .clone()
        });
        let focused = self
            .session_anchor_handle(&session.id, false)
            .into_iter()
            .chain(&return_focus)
            .any(|handle| handle.is_focused(window));
        // The actions take the state's place on hover, with the menu open, or with the keyboard on "…" (canon: "⋯ on
        // hover"). The hover card says the state meanwhile.
        let actions_open = has_menu && (menu_open || focused || self.peek.hovers(&session.id));
        let mark = self.session_mark(session, cx);
        // A subsession under it that waits on the person shows on its row too, folded or not: needing the person outranks
        // every other state (`sidebar::loudest`). The hover card still says the parent's own state.
        let shown_mark = if family.needs_you_below {
            crate::code::Status::NeedsYou
        } else {
            mark
        };
        let actions = h_flex()
            .flex_none()
            .gap(px(2.))
            .items_center()
            .when_some(aside, |cluster, aside| {
                let id = session.id.clone();
                let (icon, label) = match aside {
                    Aside::Snoozed => (Lucide::AlarmClockOff, "Unsnooze"),
                    Aside::Settled => (Lucide::ListPlus, "Keep in list"),
                };
                cluster.child(
                    small_button(SharedString::from(format!("session-return-{id}")), icon, palette)
                        .when_some(return_focus.as_ref(), |button, focus| {
                            button.track_focus(focus).tab_index(0)
                        })
                        .focus(|style| style.bg(palette.selected))
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.return_session_to_list(&id, aside, cx);
                        })),
                )
            })
            .child(
                more.when_some(self.session_anchor_handle(&session.id, false), |button, focus| {
                    button.track_focus(focus).tab_index(0)
                }),
            );
        // A session on a cloud machine shows a cloud for its idle mark, and its machine's state before it. The row
        // carries no age and no state word: the hover card says both.
        let cloud = self.cloud_row_state(session, mark);
        let mut machine_state = cloud
            .as_ref()
            .and_then(|row| row.machine)
            .zip(session.machine.as_deref())
            .map(|(mark, machine)| super::sidebar_machines::machine_state_mark(machine, mark, palette));
        // In a Gateway project's group, cloud is the default: a cloud session shows no cloud, and a session on this
        // computer is tagged "local" (P-154).
        let gateway_here = self
            .gateway_view(cx)
            .and_then(|gateway| gateway.session_here(&session.id));
        // In select mode the row's round check says whether it is picked (`sidebar_select.rs`); its state mark stays.
        let selecting = kind == RowKind::Listed && self.selecting(sb);
        let picked = selecting && sb.filter.picked.has(&session.id);
        // The row ends in one mark, in the state slot: its own, else its machine's (a moon or a dot, which only a cloud
        // machine has), else a cloud at rest. A moon beside the slot, with the empty slot folded, sat at the row's very
        // end, right of every working mark. With a mark of its own the row keeps the machine's mark beside the slot.
        // A leaving or returning row draws its moving mark in place, so the mark fades and folds with the row. Drawn
        // over the list, it stayed in full light after the row folded, until a slow delete answered. A folded row
        // draws no mark, so nothing asks for frames while the call waits (`row_exit.rs`).
        let state_mark = super::sidebar::row_mark(shown_mark)
            .filter(|_| !exit.is_some_and(|frame| frame.height == 0.))
            .map(|mark| {
                super::sidebar_marks::in_place_while(exit.is_some(), || {
                    super::sidebar::status_mark(&session.id, mark, palette)
                })
            })
            .or_else(|| machine_state.take())
            .or_else(|| {
                // A cloud child in its local parent's tree shows no cloud either: it is one of the tree's sessions.
                (cloud.is_some() && !self.cloud_child_in_local_tree(session) && !self.in_gateway_group(session, cx))
                    .then(|| super::sidebar_machines::cloud_glyph(palette))
            });
        let marked = state_mark.is_some();
        let slot_id = format!("session-mark-slot-{}", session.id);
        let mark_slot = super::sidebar::state_slot(state_mark).debug_selector(move || slot_id);
        let state = if actions_open {
            actions.into_any_element()
        } else {
            h_flex()
                .h_full()
                .items_center()
                .child(mark_slot)
                // Collapsed to zero width, the cluster still paints so "Unsnooze" / "Keep in list" stay in the tab order.
                .child(motion::collapse_width(
                    SharedString::from(format!("session-actions-{}", session.id)),
                    true,
                    0.,
                    super::sidebar::ROW,
                    actions,
                ))
                .into_any_element()
        };
        let agent_name = crate::paths::agent_logos() && self.agent_known(session);
        let local = gateway_here == Some(true);
        // A parent counts its subsessions' pull requests with its own (`pull_rollup.rs`).
        let rollup = self.pull_card.rollups.get(&session.id);
        let own = rollup
            .is_none()
            .then(|| crate::pr_watch::aggregate(&session.id))
            .flatten();
        let pulls = rollup.as_ref().map(|rollup| &rollup.aggregate).or(own.as_deref());
        let ended = pulls.is_some_and(|pulls| pulls.ended());
        let pull = pulls.map(|pulls| pull_marks(&session.id, pulls, palette));
        // A parent's caret, after its title (canon `session_row` "parent-chevron": "⌄ after a parent's title"), then how
        // many subsessions sit under it, as a project's head counts its sessions. The caret folds them under the row.
        let parent_caret = (family.children > 0).then(|| {
            let open = !sb.folded_parents.contains(&session.id);
            let id = session.id.clone();
            let selector = format!("session-fold-{}", session.id);
            h_flex()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .flex_none()
                .h_full()
                .items_center()
                .gap(px(4.))
                .mr(px(6.))
                .cursor_pointer()
                .on_click(sb.on(move |sb, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    sb.toggle_parent_fold(&id, cx);
                }))
                .child(super::disclosure(
                    SharedString::from(format!("session-caret-{}", session.id)),
                    open,
                    palette.icon,
                ))
                .child(hint(family.children.to_string(), palette))
        });
        let meta_shown = agent_name || pull.is_some() || local || machine_state.is_some() || parent_caret.is_some();
        let meta = h_flex()
            .flex_none()
            .h_full()
            .items_center()
            .gap(px(6.))
            // The harness's mark, as the hover card and the new-session form draw it; its name is the tooltip.
            .when(agent_name, |meta| {
                let name = crate::agents::ui(session.agent).short_name();
                let selector = format!("session-agent-{}", session.id);
                // In the state slot's box: on a row with no mark the slot folds and the logo ends the row, on the
                // same centre as a moon or a working mark in the next row.
                meta.child(
                    super::sidebar::state_slot(None)
                        .id(SharedString::from(selector.clone()))
                        .debug_selector(move || selector)
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(name).build(window, cx))
                        .child(super::model_menu::maker_mark(
                            super::new_code::agent_maker(session.agent),
                            12.,
                            palette,
                        )),
                )
            })
            .children(pull)
            .when(local, |meta| meta.child(super::gateway_rows::local_tag(palette)))
            .children(machine_state);
        // Beside the pull request icon or a tag, an empty state slot and its gap would leave a blank at the row's end:
        // the slot folds away there and opens, at the hover pace, when a mark or the hover actions take it. A row with nothing else
        // in its tail keeps the empty slot, so idle titles still end in one column. A snoozed or settled row keeps it
        // too: its return button stays in the tab order. Folded, the slot still paints, so "…" stays a tab stop.
        let folds = meta_shown && aside.is_none();
        let state = motion::collapse_width(
            SharedString::from(format!("session-state-{}", session.id)),
            folds && !marked && !actions_open,
            0.,
            super::sidebar::ROW,
            h_flex()
                .h_full()
                .items_center()
                .when(meta_shown, |slot| slot.pl(px(6.)))
                .child(state),
        );
        let tail = h_flex()
            .flex_none()
            .h_full()
            .items_center()
            .children(parent_caret)
            .child(meta)
            .child(state);
        let row = thread_row_marked(
            SharedString::from(format!("code-{}", session.id)),
            session.title.clone().into(),
            session.name.as_deref().filter(|name| !name.is_empty()),
            None,
            None,
            selected,
            picked,
            // The card shows the whole title, so the title has no tooltip of its own.
            false,
            None,
            palette,
        )
        // A merged or closed pull request's row recedes to the faint tone; hover still brings it up.
        .when(ended && !selected && !picked, |row| row.text_color(palette.faint))
        .on_hover({
            let id = session.id.clone();
            cx.listener(move |this, hovered: &bool, _, cx| this.hover_session_row(&id, *hovered, cx))
        })
        // A press opens the session or its menu: the card gets out of the way.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.peek.dismiss();
                cx.notify();
            }),
        )
        .relative()
        // Session rows sit under a project or group: the indent is inside the row, so its pill runs from x=8.
        .pl(px(indent))
        // Select mode's round check, in the indent just before the title.
        .when(selecting, |row| {
            row.child(super::sidebar_select::row_check(
                picked,
                (indent - 22.).max(4.),
                palette,
            ))
        })
        // A pinned session stays at the top of its project (`session_order.rs`); the pin says why it sits there.
        .when(session.pinned, |row| {
            row.child(glyph(Lucide::Pin, palette.faint).size(px(12.)))
        })
        .child(tail)
        // The card hangs from the row's right edge, beside the sidebar.
        .children(if menu_open || exit.is_some_and(|exit| exit.leaving) {
            None
        } else {
            self.render_session_peek(session, mark, now, palette, window, cx)
        })
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            if kind != RowKind::Listed {
                this.open_unread(&clicked, kind, window, cx);
            } else if !this.pick_click(&clicked, event.modifiers(), cx) {
                this.open_code(&clicked, window, cx);
            }
        }))
        .on_mouse_down(MouseButton::Right, {
            let id = session.id.clone();
            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.peek.dismiss();
                if !has_menu {
                    return;
                }
                this.remember_session_anchor(&id, false, cx);
                this.open_overlay(Overlay::SessionMenu(SessionMenu {
                    id: id.clone(),
                    page: MenuPage::Main,
                    in_title: false,
                }));
                cx.notify();
            })
        })
        .when_some(
            // While it leaves, the page it was on (the state has let go of it already).
            motion::presence_of(
                format!("session-menu-row-{}", session.id),
                self.overlay
                    .session_menu()
                    .as_ref()
                    .filter(|menu| menu.id == session.id && !menu.in_title)
                    .map(|menu| menu.page),
                cx,
            ),
            |row, (phase, page)| row.child(self.render_session_menu(session, now, phase, page, false, palette, cx)),
        );
        let row: AnyElement = match super::session_tree::handoff_line(session) {
            Some(line) => v_flex()
                .child(row)
                .child(
                    div()
                        .pl(px(indent + 24.))
                        .h(px(super::session_tree::HANDOFF_CAPTION_HEIGHT))
                        .line_height(px(super::session_tree::HANDOFF_CAPTION_HEIGHT))
                        .text_size(px(11.))
                        .text_color(palette.faint)
                        .child(line),
                )
                .into_any_element(),
            None => row.into_any_element(),
        };
        match exit {
            Some(frame) => row_exit::draw(
                row,
                &session.id,
                super::session_tree::row_height(session),
                frame,
                palette,
                window,
            ),
            None => row,
        }
    }

    /// Session `id`'s row while its title is renamed in place: the field, at the row's `indent`. None otherwise.
    pub(super) fn render_rename_row(
        &self,
        id: &str,
        indent: f32,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let form = self.rename.as_ref().and_then(|open| open.session(id, false))?;
        Some(
            h_flex()
                .h(px(ROW))
                .pl(px(indent))
                .pr(px(8.))
                .gap(px(8.))
                .rounded(px(8.))
                .bg(palette.selected)
                .text_size(px(ROW_TEXT))
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.rename = None;
                    this.session_anchor = None;
                    cx.notify();
                }))
                .child(div().flex_1().min_w(px(0.)).child(form.clone()))
                .into_any_element(),
        )
    }

    /// The "Snoozed" and "Settled" groups under the projects, folded until clicked, each with its count.
    pub(super) fn render_aside_groups(
        &self,
        sb: &Sidebar,
        now: i64,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // The same members select mode reads for its order and the group's check (`sidebar_select.rs`).
        let groups = [Aside::Snoozed, Aside::Settled].map(|group| (group, self.aside_members(group, now)));
        let mut drawn: Vec<AnyElement> = groups
            .into_iter()
            .map(|(group, sessions)| self.render_aside_slot(sb, group, sessions, palette, window, cx))
            .collect();
        // During a drag that rests over "Snoozed", its presets open under it (`session_snooze_drops.rs`).
        drawn.insert(1, self.render_snooze_drops(sb, palette, cx));
        v_flex().children(drawn)
    }

    /// One aside group, or, empty, the target it opens as while a dragged session could go in it.
    fn render_aside_slot(
        &self,
        sb: &Sidebar,
        group: Aside,
        sessions: Vec<&CodeSession>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        {
            let place = super::session_drag::Place::Aside(group);
            let icon = match group {
                Aside::Snoozed => Lucide::AlarmClock,
                Aside::Settled => Lucide::CircleCheck,
            };
            // An empty group opens only while a dragged session could go in it: a place to drop it.
            if sessions.is_empty() {
                let open = self.drag_could_land(sb, &place, cx);
                let head = self.history_head(sb, group.label(), icon, None, false, None, palette);
                let zone = self.drop_zone(
                    sb,
                    head.into_any_element(),
                    format!("{place:?}"),
                    super::session_drag::Target::Group(place),
                    palette,
                    cx,
                );
                return motion::reveal(
                    SharedString::from(format!("aside-zone-{}", group.label())),
                    open,
                    Some(zone),
                )
                .into_any_element();
            }
            self.render_aside_group(sb, group, place, icon, sessions, palette, window, cx)
        }
    }

    /// One aside group with sessions: its head, and its rows while it is open.
    #[allow(clippy::too_many_arguments)]
    fn render_aside_group(
        &self,
        sb: &Sidebar,
        group: Aside,
        place: super::session_drag::Place,
        icon: Lucide,
        sessions: Vec<&CodeSession>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = code::now_ms();
        let open = sb.open_aside.contains(&group);
        let expansion = sb
            .aside_fold_motion
            .get(&group)
            .copied()
            .unwrap_or_else(|| super::folder_motion::Transition::settled(if open { 1. } else { 0. }));
        let check = self.group_check(
            sb,
            group.label(),
            group.label(),
            sessions.iter().map(|session| session.id.clone()).collect(),
            palette,
            cx,
        );
        let head = self
            .history_head(sb, group.label(), icon, Some(sessions.len()), open, check, palette)
            .on_click(sb.on(move |sb, _, _, cx| {
                if !sb.open_aside.remove(&group) {
                    sb.open_aside.insert(group);
                }
                sb.save_folds();
                let open = sb.open_aside.contains(&group);
                // The same fold as a project's sessions (`render_projects`).
                sb.aside_fold_motion
                    .entry(group)
                    .or_insert_with(|| super::folder_motion::Transition::settled(if open { 0. } else { 1. }))
                    .retarget(if open { 1. } else { 0. }, motion::UI_LONG);
                cx.notify();
            }));
        // While it folds shut, it keeps its rows until the motion ends. Each row is one ROW tall, less
        // what a deleted one has folded (`row_exit.rs`).
        let height = sb.row_exits.height(
            sessions
                .iter()
                .map(|session| (session.id.as_str(), super::session_tree::row_height(session))),
            std::time::Instant::now(),
            cx.reduce_motion(),
        );
        // While the group folds, its rows' moving marks fold and fade with it (`sidebar_marks::in_place_while`).
        let rows: Vec<AnyElement> = super::sidebar_marks::in_place_while(expansion.moving(), || {
            if !expansion.visible() {
                return Vec::new();
            }
            sessions
                .into_iter()
                .map(|session| {
                    let row = self.render_session_row(sb, session, Some(group), now, palette, window, cx);
                    self.drag_row(sb, row, session, place.clone(), 0, None, palette, cx)
                })
                .collect()
        });
        let body = expansion.draw(
            div().flex_none().child(v_flex().flex_none().children(rows)),
            format!("aside-rows-{}", group.label()),
            move |frame, value| {
                frame
                    .h(px(height * value))
                    .opacity(value)
                    .when(value < 1., |frame| frame.overflow_hidden())
            },
        );
        // The whole group takes a dropped session, its rows as well as its head.
        self.drop_zone(
            sb,
            v_flex().child(head).child(body).into_any_element(),
            format!("{place:?}"),
            super::session_drag::Target::Group(place),
            palette,
            cx,
        )
    }

    pub(super) fn toggle_session_menu(
        &mut self,
        id: &str,
        in_title: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.peek.dismiss();
        if self
            .overlay
            .session_menu()
            .is_some_and(|menu| menu.id == id && menu.in_title == in_title)
        {
            self.restore_session_anchor(window, cx);
            self.overlay.close_session_menu();
        } else {
            self.remember_session_anchor(id, in_title, cx);
            if let Some(anchor) = &self.session_anchor {
                window.focus(&anchor.handle, cx);
            }
            self.open_overlay(Overlay::SessionMenu(SessionMenu {
                id: id.to_string(),
                page: MenuPage::Main,
                in_title,
            }));
        }
        cx.notify();
    }

    pub(super) fn set_menu_page(&mut self, page: MenuPage, cx: &mut Context<Self>) {
        let Some(menu) = self.overlay.session_menu_mut() else {
            cx.notify();
            return;
        };
        menu.page = page;
        // Move to section opens on the session's section, however far down a long list it is.
        if page == MenuPage::MoveToSection {
            let id = menu.id.clone();
            let current = self.groups.groups.section_of(&id).map(|section| section.id.clone());
            let sections = self.groups.groups.sections();
            super::section_pick::open_on(&self.groups.section_scroll, sections, current.as_deref());
        }
        cx.notify();
    }

    /// The session's menu (`SessionMenu` in the Nexus app), on `page`, drawn as `phase` (`motion::presence_of`, so a
    /// menu closed from a sub-page leaves showing that page), under the title's button or beside its row.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_session_menu(
        &self,
        session: &CodeSession,
        now: i64,
        phase: motion::Phase,
        page: MenuPage,
        in_title: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let available = self
            .projects
            .iter()
            .flat_map(|project| &project.sessions)
            .chain(&self.code_list.archived)
            .filter(|candidate| candidate.machine == session.machine)
            .map(|candidate| candidate.id.as_str());
        let source = nexus_workbench::send_back::source_id(&session.id, session.source.as_deref(), available)
            .and_then(|id| self.session_by_id(id))
            .map(|source| (source.id.clone(), source.title.clone()));

        let supported = match &session.machine {
            Some(machine) => crate::machines::get().offers(machine, nexus_workbench::moving::FEATURE),
            None => self.runner.is_some(),
        };
        let repository = self
            .projects
            .iter()
            .find(|project| project.id == session.project_id)
            .is_some_and(|project| project.branch.is_some());
        let move_offered = nexus_workbench::moving::menu_offered(
            supported,
            session.has_worktree,
            session.parent.is_some(),
            session.side_chat,
            repository,
        );
        let move_blocked = nexus_workbench::moving::menu_blocked(session.activity.status);
        // Which rows show, by where it runs and whether it was read (`session_menu_offer.rs`).
        let offer = super::session_menu_offer::offer(self.menu_place(session), in_title);
        // A cloud session's id as Gateway knows it, else the one the app has.
        let copy_id = offer.copy_id.then(|| {
            self.cloud_machine_of_session(&session.id)
                .and_then(|machine| machine.info.session_id.clone())
                .unwrap_or_else(|| session.id.clone())
        });

        let id = session.id.clone();
        let item = |key: &str, icon: Option<Lucide>, label: SharedString| {
            let selector = format!("session-{key}-{id}");
            h_flex()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .h(px(30.))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .children(icon.map(|icon| {
                    let tone = if key == "delete" {
                        palette.destructive
                    } else {
                        palette.icon
                    };
                    glyph(icon, tone).size(px(16.))
                }))
                .child(div().flex_1().truncate().child(label))
        };
        // The top bar's own rows, made before `update` holds `cx`.
        let title = (in_title && offer.read && matches!(page, MenuPage::Main))
            .then(|| self.title_menu_items(session, palette, cx));
        let update = |args: UpdateArgs| {
            cx.listener(move |this: &mut Workspace, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                // A cloud session archives by deleting its machine (`archive.ts`): no Undo.
                if args.archived == Some(true)
                    && let Some(machine) = this.cloud_machine_for(&args.thread_id)
                {
                    this.overlay.close_session_menu();
                    this.end_cloud(&args.thread_id, &machine, End::Archive, false, window, cx);
                    return;
                }
                this.change_session(args.clone(), cx);
            })
        };
        let thread = |id: &str| UpdateArgs {
            thread_id: id.to_string(),
            ..UpdateArgs::default()
        };
        let mut body = menu_box(
            SharedString::from(format!("session-menu-{id}")),
            if matches!(
                page,
                MenuPage::Fork
                    | MenuPage::MoveWorktree
                    | MenuPage::RestartOrchestration
                    | MenuPage::KeepAwake
                    | MenuPage::Delete
            ) {
                crate::tokens::menu::CONFIRM_WIDTH
            } else if matches!(page, MenuPage::Snooze | MenuPage::SnoozeCustom) {
                // Its longest row, "Until tomorrow morning" with its wake time, and the custom time page in its place.
                crate::tokens::menu::SNOOZE_WIDTH
            } else {
                crate::tokens::menu::MIN_WIDTH
            },
            palette,
        )
        .text_size(px(ROW_TEXT))
        .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
            this.overlay.close_session_menu();
            this.session_anchor = None;
            cx.notify();
        }));
        let local = chrono::Local::now();
        match page {
            MenuPage::Main => {
                let snoozed = session.snoozed_until.is_some_and(|until| until > now);
                let chevron = || glyph(Lucide::ChevronRight, palette.faint).size(px(14.));
                let (title_terminal, title_git, title_move, title_subsessions, title_stop, title_remove_worktree) =
                    match title {
                        Some(title) => (
                            Some(title.terminal),
                            Some(title.git),
                            Some(title.move_to),
                            title.subsessions,
                            Some(title.stop),
                            title.remove_worktree,
                        ),
                        None => (None, None, None, None, None, None),
                    };
                // As designed: no icons, groups cut by a line. The groups follow what a person came to do, most used
                // first, and Delete last (`with_separators`).
                //
                // Select, alone at the top: select mode with this session picked, for the bar's bulk actions
                // (`sidebar_select.rs`). Only from the sidebar's row: the archived list and the top bar have no checks
                // to pick more with.
                let mut select = Vec::new();
                if offer.read && !session.archived && !in_title {
                    select.push(
                        item("select", None, tr("Select"))
                            .on_click({
                                let id = id.clone();
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.start_select(&id, cx);
                                })
                            })
                            .into_any_element(),
                    );
                }

                // Open: go to the work.
                let mut open = Vec::new();
                // A cloud session not read yet: its row stands in for it, so the menu opens it too.
                if offer.open {
                    open.push(
                        item("open", None, tr("Open"))
                            .on_click({
                                let id = id.clone();
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.overlay.close_session_menu();
                                    this.session_anchor = None;
                                    this.open_cloud_session(&id, window, cx);
                                    cx.notify();
                                })
                            })
                            .into_any_element(),
                    );
                }
                // A folder on this computer: a cloud session's is on its machine (`code_run::editor_folder`).
                if offer.open_editor {
                    open.push(
                        item("open-editor", None, "Open in editor".into())
                            .on_click({
                                let id = id.clone();
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.overlay.close_session_menu();
                                    this.open_session_editor(&id, None, None, cx);
                                })
                            })
                            .into_any_element(),
                    );
                }
                // A subsession opens beside its parent, in the parent's Workbench (`subsession_view.rs`).
                if offer.read && super::subsession_view::beside(session).is_some() {
                    open.push(
                        item("open-beside", None, super::subsession_view::OPEN_BESIDE.into())
                            .on_click({
                                let id = id.clone();
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.overlay.close_session_menu();
                                    this.open_subsession_beside(&id, window, cx);
                                })
                            })
                            .into_any_element(),
                    );
                }
                open.extend(title_terminal);
                open.extend(title_git);
                if let Some(branch) = session.branch.clone() {
                    open.push(
                        item("branch", None, "Copy branch name".into())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                crate::ui::clipboard::write(branch.clone(), cx);
                                this.overlay.close_session_menu();
                                this.restore_session_anchor(window, cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                if let Some(copied) = copy_id {
                    open.push(
                        item("copy-id", None, tr("Copy session ID"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                crate::ui::clipboard::write(copied.clone(), cx);
                                this.overlay.close_session_menu();
                                this.restore_session_anchor(window, cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }

                // Organize: where it sits in the list. Rename and Pin reach a sleeping cloud machine as a call the
                // person makes, which wakes it (`Machines::call`).
                let mut organize = Vec::new();
                if offer.change {
                    organize.push(
                        item("rename", None, "Rename".into())
                            .on_click({
                                let id = id.clone();
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.start_rename(&id, in_title, window, cx);
                                })
                            })
                            .into_any_element(),
                    );
                }
                if offer.change && !session.archived {
                    organize.push(
                        item("pin", None, if session.pinned { "Unpin" } else { "Pin" }.into())
                            .on_click(update(UpdateArgs {
                                pinned: Some(!session.pinned),
                                ..thread(&id)
                            }))
                            .into_any_element(),
                    );
                }
                // A linked session goes with the one that started it, so only a top one moves (`session_drop.rs`).
                // A detached one is a top one now (`session_tree::detach`).
                if offer.read && !session.archived && super::session_tree::listed_parent(session).is_none() {
                    organize.push(
                        item("move-section", None, tr("Move to section"))
                            .child(chevron())
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.set_menu_page(MenuPage::MoveToSection, cx);
                            }))
                            .into_any_element(),
                    );
                }
                // Canon `session_row` menu: "Detach to top level", only on a child session. Its row moves to the top
                // of its project; it stays its parent's subsession (`session_tree::detach`).
                if offer.read && super::session_tree::detach_offered(session) {
                    organize.push(
                        item("detach", None, tr("Detach to top level"))
                            .on_click({
                                let id = id.clone();
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.detach_session(&id, window, cx);
                                })
                            })
                            .into_any_element(),
                    );
                }
                if offer.read && !session.archived {
                    organize.push(
                        item(
                            "snooze",
                            None,
                            if snoozed { "Snooze until another time" } else { "Snooze" }.into(),
                        )
                        .child(chevron())
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.set_menu_page(MenuPage::Snooze, cx);
                        }))
                        .into_any_element(),
                    );
                }
                if offer.read && snoozed {
                    organize.push(
                        item("wake", None, "Unsnooze".into())
                            .on_click(update(UpdateArgs {
                                snoozed_until: Some(0),
                                ..thread(&id)
                            }))
                            .into_any_element(),
                    );
                }
                // Settled by hand, as a merge settles it: it leaves the list for the "Settled" group.
                if offer.read && !session.archived && !session.settled {
                    organize.push(
                        item("settle", None, "Settle".into())
                            .on_click({
                                let id = id.clone();
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.overlay.close_session_menu();
                                    this.settle_sessions(vec![id.clone()], cx);
                                })
                            })
                            .into_any_element(),
                    );
                }
                if offer.read && session.settled {
                    organize.push(
                        item("keep", None, "Keep in list".into())
                            .on_click(update(UpdateArgs {
                                keep_listed: Some(true),
                                ..thread(&id)
                            }))
                            .into_any_element(),
                    );
                }

                // Branch out: a copy of the session, or the session sent on. "…" marks a row that asks for more.
                // Each needs the session's events or files, which only its machine has before it is read.
                let mut branch_out = Vec::new();
                branch_out.extend(title_move);
                if offer.read {
                    branch_out.push(
                        item("fork", None, "Fork…".into())
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_fork_points(id.clone(), window, cx);
                                    this.probe_plans(cx);
                                    if let Some(runner) = &this.runner {
                                        runner.load_access();
                                    }
                                }
                            }))
                            .into_any_element(),
                    );
                }
                if let Some((source_id, title)) = source.filter(|_| offer.read) {
                    let fork = id.clone();
                    branch_out.push(
                        item("send-back", None, "Send back to source".into())
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(nexus_workbench::send_back::hint(&title))
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.send_back_to_source(fork.clone(), source_id.clone(), window, cx);
                            }))
                            .into_any_element(),
                    );
                }
                if offer.read && move_offered {
                    branch_out.push(
                        item("move-worktree", None, "Move to a new worktree…".into())
                            .opacity(if move_blocked.is_some() { 0.45 } else { 1.0 })
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(
                                    move_blocked.unwrap_or("Its own branch and folder, with the uncommitted changes"),
                                )
                                .build(window, cx)
                            })
                            .when(move_blocked.is_none(), |item| {
                                item.on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.set_menu_page(MenuPage::MoveWorktree, cx);
                                }))
                            })
                            .into_any_element(),
                    );
                }
                if offer.read {
                    branch_out.push(
                        item("share-artifact", None, "Share as artifact…".into())
                            .on_click({
                                let id = id.clone();
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_session_share(&id, window, cx);
                                })
                            })
                            .into_any_element(),
                    );
                    branch_out.push(
                        item("export", None, "Export".into())
                            .child(chevron())
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.set_menu_page(MenuPage::Export, cx);
                            }))
                            .into_any_element(),
                    );
                }

                // The agent: how it runs. The top bar adds Allow subsessions and Stop agent.
                let mut agent: Vec<AnyElement> = title_subsessions.into_iter().collect();
                // It holds this computer awake: a cloud session runs on its own machine.
                if offer.keep_awake {
                    agent.push(
                        item("keep-awake", None, "Keep awake".into())
                            .child(hint(super::sidebar_awake::choice_label(&id), palette))
                            .child(chevron())
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.set_menu_page(MenuPage::KeepAwake, cx);
                            }))
                            .into_any_element(),
                    );
                }
                agent.extend(title_stop);

                // Remove, last: Archive, then Delete in red.
                let mut remove = vec![
                    item(
                        "archive",
                        None,
                        if session.archived {
                            "Restore from the archive"
                        } else {
                            "Archive"
                        }
                        .into(),
                    )
                    .on_click(update(UpdateArgs {
                        archived: Some(!session.archived),
                        ..thread(&id)
                    }))
                    .into_any_element(),
                ];
                // CANON GAP: the canon's session menu has no such item (nav.yaml session_row menu); it sits after
                // Archive, as the spec's Settle step asks.
                if offer.read
                    && nexus_workbench::crew_chips::archive_with_subsessions(
                        session.archived,
                        self.open_subsessions(&id).len(),
                    )
                {
                    let id = id.clone();
                    remove.push(
                        item("archive-tree", None, "Archive with subsessions".into())
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(super::archive::ARCHIVE_TREE_TIP)
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.archive_with_subsessions(id.clone(), window, cx);
                            }))
                            .into_any_element(),
                    );
                }
                remove.extend(title_remove_worktree);
                remove.push(
                    item("delete", None, "Delete…".into())
                        .text_color(palette.destructive)
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.set_menu_page(MenuPage::Delete, cx);
                        }))
                        .into_any_element(),
                );

                let sep = || {
                    div()
                        .h(px(1.))
                        .mx(px(4.))
                        .my(px(3.))
                        .bg(palette.menu_ring())
                        .into_any_element()
                };
                body = body.children(with_separators(
                    [select, open, organize, branch_out, agent, remove],
                    sep,
                ));
            }
            MenuPage::Fork => {
                let busy = self.fork_in_progress(&id);
                let points = self
                    .code_state
                    .fork_points
                    .as_ref()
                    .filter(|open| open.id == id)
                    .and_then(|open| open.points.as_ref());
                let muted = |text: SharedString| div().px(px(8.)).py(px(6.)).text_color(palette.muted).child(text);
                body = body
                    .child(
                        item("back", Some(Lucide::ChevronLeft), "Fork from which point?".into()).on_click(
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.set_menu_page(MenuPage::Main, cx);
                            }),
                        ),
                    )
                    .child(muted(
                        "A new session in a worktree of its own, with the files as they were then and the conversation up to there."
                            .into(),
                    ));
                let forkable = match points {
                    None => {
                        body = body.child(muted("Reading the turns…".into()));
                        false
                    }
                    Some(Err(error)) => {
                        body = body.child(muted(format!("Couldn't read the turns: {error}").into()));
                        false
                    }
                    Some(Ok(points)) if points.is_empty() => {
                        body = body.child(
                            muted("Nothing to fork yet: no turn has finished with its files recorded.".into())
                                .debug_selector(|| "fork-nothing-yet".into()),
                        );
                        false
                    }
                    Some(Ok(points)) => {
                        for point in points {
                            let turn = point.turn;
                            let label = if busy { "Forking…".into() } else { point.label.clone() };
                            let row = item(&format!("fork-turn-{turn}"), Some(Lucide::GitFork), label.into())
                                .when(!point.text.is_empty(), |row| {
                                    row.child(hint(point.text.clone(), palette))
                                });
                            body = body.child(if busy {
                                row.opacity(0.45).cursor_default()
                            } else {
                                let id = id.clone();
                                row.on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.fork_session(id.clone(), Some(turn), None, window, cx);
                                }))
                            });
                        }
                        !busy
                    }
                };
                if forkable {
                    body = body.child(muted("The latest turn with another subscription:".into()));
                }
                // The probes describe this computer, never a remote server's accounts. A note that has a way on shows
                // it (`place_links.rs`).
                let mut way_on = None;
                let refused = self
                    .code_form
                    .access
                    .as_ref()
                    .is_some_and(|access| !access.subscriptions);
                let cloud = (forkable && !refused)
                    .then(|| super::cloud_accounts::render_fork(self, &id, palette, cx))
                    .flatten();
                let message = if !forkable || cloud.is_some() {
                    None
                } else if session.machine.is_some() && !refused {
                    Some("Other subscriptions are available for local sessions.")
                } else if self.code_form.access.is_none() {
                    Some("Checking subscriptions…")
                } else if !self
                    .code_form
                    .access
                    .as_ref()
                    .is_some_and(|access| access.subscriptions)
                {
                    Some("Subscriptions are unavailable under your current organization settings.")
                } else {
                    match self.plan_probe.reading() {
                        None => Some("Checking subscriptions…"),
                        Some(Err(_)) => {
                            way_on = Some(self.render_fork_plans_failed(palette, cx));
                            None
                        }
                        Some(Ok(plans)) => {
                            let signed: Vec<_> = plans
                                .iter()
                                .filter(|plan| {
                                    plan.signed_in
                                        && nexus_workbench::harness::harness(plan.agent).allows_subscription_fork()
                                })
                                .collect();
                            if signed.is_empty() && !self.plan_probe.waiting().is_empty() {
                                Some("Checking subscriptions…")
                            } else if signed.is_empty() {
                                way_on = Some(self.render_fork_no_subscription(palette, cx));
                                None
                            } else {
                                for (index, plan) in signed.into_iter().enumerate() {
                                    let vendor = crate::pages::subscriptions::vendor(plan.agent);
                                    let account = plan
                                        .email
                                        .as_deref()
                                        .or(plan.account.as_deref())
                                        .unwrap_or("Default account");
                                    let label = format!("{vendor} · {account}");
                                    let target = nexus_workbench::ForkSubscription {
                                        agent: plan.agent,
                                        account: plan.account.clone(),
                                    };
                                    let id = id.clone();
                                    body =
                                        body.child(item(&format!("fork-plan-{index}"), None, label.into()).on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.fork_session(id.clone(), None, Some(target.clone()), window, cx);
                                            }),
                                        ));
                                }
                                None
                            }
                        }
                    }
                };
                if let Some(message) = message {
                    body = body.child(div().px(px(8.)).py(px(6.)).text_color(palette.muted).child(message));
                }
                body = body.children(way_on).children(cloud);
            }
            MenuPage::Snooze => {
                body = body
                    .children(
                        snooze::presets(local)
                            .into_iter()
                            .enumerate()
                            .map(|(index, (label, at))| {
                                item(&format!("snooze-{index}"), None, label.into())
                                    .child(hint(snooze::wake_text(at, local), palette))
                                    .on_click(update(UpdateArgs {
                                        snoozed_until: Some(at),
                                        ..thread(&id)
                                    }))
                            }),
                    )
                    .child(item("custom-time", None, "Custom time…".into()).on_click(cx.listener(
                        |this, _, window, cx| {
                            cx.stop_propagation();
                            this.begin_custom_snooze(window, cx);
                        },
                    )));
            }
            MenuPage::SnoozeCustom => {
                if let Some(custom) = &self.custom_snooze {
                    let value = custom.input.read(cx).value();
                    let at = nexus_workbench::snooze::custom_time(&value, local);
                    body = body
                        .child(div().px(px(8.)).py(px(6.)).child("Snooze until"))
                        .child(div().px(px(8.)).child(Input::new(&custom.input)))
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(6.))
                                .text_size(px(12.))
                                .text_color(palette.muted)
                                .child(if !value.is_empty() && at.is_none() {
                                    "Pick a time later than now."
                                } else {
                                    "Local time · YYYY-MM-DDTHH:MM"
                                }),
                        )
                        .child(
                            h_flex()
                                .justify_end()
                                .gap(px(6.))
                                .child(item("cancel-custom", None, "Cancel".into()).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.custom_snooze = None;
                                        this.set_menu_page(MenuPage::Snooze, cx);
                                    },
                                )))
                                .child(
                                    item("save-custom", None, "Snooze".into())
                                        .opacity(if at.is_some() { 1.0 } else { 0.4 })
                                        .when_some(at, |item, at| {
                                            item.on_click(update(UpdateArgs {
                                                snoozed_until: Some(at),
                                                ..thread(&id)
                                            }))
                                        }),
                                ),
                        );
                }
            }
            MenuPage::RestartOrchestration => {
                body = body
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .child("Restart the agent to add the subsession tools?"),
                    )
                    .child(
                        div()
                            .px(px(8.))
                            .pb(px(6.))
                            .text_size(px(12.))
                            .text_color(palette.muted)
                            .child("Your next message resumes the conversation in the new process."),
                    )
                    .child(
                        item("restart-later", None, "Later".into()).on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.overlay.close_session_menu();
                            cx.notify();
                        })),
                    )
                    .child(item("restart-agent", None, "Restart agent".into()).on_click({
                        let id = id.clone();
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.overlay.close_session_menu();
                            if let Some(runs) = this.runs(&id) {
                                runs.stop(id.clone());
                            }
                            cx.notify();
                        })
                    }));
            }
            MenuPage::MoveWorktree => {
                let project = self
                    .projects
                    .iter()
                    .find(|project| project.id == session.project_id)
                    .map(|project| project.name.as_str())
                    .unwrap_or("the project folder");
                body = body.child(div().px(px(8.)).py(px(6.)).child("Move this session to a new worktree?"))
                    .child(div().px(px(8.)).py(px(6.)).text_size(px(12.)).text_color(palette.muted).child(format!(
                        "The uncommitted changes in {project} go with it, on a branch of its own. {project} is left clean. The agent resumes in the new folder at your next message.")))
                    .children(move_blocked.map(|note| div().px(px(8.)).py(px(6.)).text_color(palette.muted).child(note)))
                    .child(h_flex().justify_end().gap(px(6.))
                        .child(item("cancel-move", None, "Cancel".into()).on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation(); this.overlay.close_session_menu(); cx.notify();
                        })))
                        .child(item("confirm-move", None, "Move".into()).opacity(if move_blocked.is_some() { 0.45 } else { 1.0 })
                            .when(move_blocked.is_none(), |item| item.on_click({
                                let id = id.clone();
                                cx.listener(move |this, _, _, cx| { cx.stop_propagation(); this.move_session_worktree(id.clone(), cx); })
                            }))));
            }
            MenuPage::Export => {
                body = body.child(
                    item("back", Some(Lucide::ChevronLeft), "Export".into()).on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.set_menu_page(MenuPage::Main, cx);
                    })),
                );
                for (key, icon, label, download) in [
                    ("export-copy", Lucide::Copy, "Copy to clipboard", false),
                    ("export-file", Lucide::Download, "Save Markdown file…", true),
                ] {
                    let id = id.clone();
                    body = body.child(item(key, Some(icon), label.into()).on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.export_code_session(&id, download, cx);
                        },
                    )));
                }
            }
            MenuPage::MoveToSection => {
                body = body.child(item("back", Some(Lucide::ChevronLeft), tr("Move to section")).on_click(
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.set_menu_page(MenuPage::Main, cx);
                    }),
                ));
                use super::section_pick::{new_section_row, project_row, section_list, section_row, separator};
                let current = self.groups.groups.section_of(&id).map(|section| section.id.clone());
                // Its own project first, where it goes back to when it is in no section, as its note says.
                let project = self
                    .projects
                    .iter()
                    .find(|project| project.id == session.project_id)
                    .map(|project| project.name.clone())
                    .unwrap_or_default();
                let move_to = |to: Option<String>| {
                    let id = id.clone();
                    cx.listener(move |this: &mut Workspace, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.move_to_section(&id, to.clone(), cx);
                    })
                };
                body = body.child(
                    project_row(
                        format!("session-section-project-{id}"),
                        project.into(),
                        current.is_none(),
                        palette,
                    )
                    .on_click(move_to(None)),
                );
                // Then the sections, in a list that scrolls once it is long, between the project and New section.
                let sections: Vec<_> = self
                    .groups
                    .groups
                    .sections()
                    .iter()
                    .map(|section| {
                        let to = section.id.clone();
                        section_row(
                            format!("session-section-{to}-{id}"),
                            section.name.clone().into(),
                            current.as_deref() == Some(to.as_str()),
                            palette,
                        )
                        .on_click(move_to(Some(to)))
                    })
                    .collect();
                if !sections.is_empty() {
                    body = body.child(separator(palette)).child(section_list(
                        format!("session-section-list-{id}"),
                        sections,
                        &self.groups.section_scroll,
                    ));
                }
                body = body.child(separator(palette)).child(
                    new_section_row(format!("session-section-new-{id}"), tr("New section"), palette).on_click(
                        cx.listener({
                            let id = id.clone();
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.new_section(Some(id.clone()), window, cx);
                            }
                        }),
                    ),
                );
            }
            MenuPage::MoveMachine => {
                body = body
                    .child(
                        item("back", Some(Lucide::ChevronLeft), tr("Move to…")).on_click(cx.listener(
                            |this, _, _, cx| {
                                cx.stop_propagation();
                                this.set_menu_page(MenuPage::Main, cx);
                            },
                        )),
                    )
                    .children(self.render_move_page(session, palette, cx));
            }
            MenuPage::KeepAwake => {
                body = body.child(
                    item("back", Some(Lucide::ChevronLeft), "Keep awake".into()).on_click(cx.listener(
                        |this, _, _, cx| {
                            cx.stop_propagation();
                            this.set_menu_page(MenuPage::Main, cx);
                        },
                    )),
                );
                let current = super::sidebar_awake::choice(&id);
                for (key, choice, label, detail) in super::sidebar_awake::CHOICES {
                    let id = id.clone();
                    body = body.child(
                        item(key, None, label.into())
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(detail).build(window, cx)
                            })
                            .when(current == choice, |item| {
                                item.child(glyph(Lucide::Check, palette.foreground).size(px(14.)))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.set_session_awake(id.clone(), choice, cx);
                            })),
                    );
                }
                body = body.children(super::sidebar_awake::holding_now(&id).map(|line| {
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .text_size(px(12.))
                        .text_color(palette.muted)
                        .child(line)
                }));
            }
            MenuPage::Delete => {
                body = body
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .text_color(palette.foreground)
                            .child(delete_title(&session.title)),
                    )
                    .child(
                        div()
                            .px(px(8.))
                            .pb(px(6.))
                            .text_color(palette.muted)
                            .child(delete_body(self.cloud_machine_for(&id).is_some())),
                    )
                    .child(
                        h_flex()
                            .px(px(4.))
                            .pb(px(4.))
                            .gap(px(6.))
                            .justify_end()
                            .child(item("keep-it", None, "Cancel".into()).on_click(cx.listener(
                                |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.overlay.close_session_menu();
                                    this.restore_session_anchor(window, cx);
                                    cx.notify();
                                },
                            )))
                            .child(
                                item("delete-it", None, "Delete".into())
                                    .text_color(palette.destructive)
                                    .on_click({
                                        let id = id.clone();
                                        cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.delete_session(id.clone(), window, cx);
                                        })
                                    }),
                            ),
                    );
            }
        }
        // From the top bar it hangs under the title, left edges aligned; from a row, under its "…".
        div()
            .absolute()
            .when(in_title, |menu| menu.left_0())
            .when(!in_title, |menu| menu.right_0())
            .top(px(if in_title { 30. } else { ROW }))
            .child(
                deferred(
                    anchored()
                        .anchor(if in_title { Anchor::TopLeft } else { Anchor::TopRight })
                        .offset(point(px(if in_title { 0. } else { -1. }), px(4.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(phase.menu("session-menu", -4., body)),
                )
                .with_priority(1),
            )
    }

    /// Change a session through this build's runner; read-only while the Nexus app holds the sessions. Archiving
    /// goes through `archive.rs`, so every caller (the menus, the palette, a key) offers Undo.
    pub(super) fn change_session(&mut self, args: UpdateArgs, cx: &mut Context<Self>) {
        self.overlay.close_session_menu();
        let args = UpdateArgs {
            thread_id: self.change_target(&args.thread_id),
            ..args
        };
        if args.archived == Some(true) {
            self.archive_with_undo(vec![args.thread_id], cx);
            return;
        }
        match self.runs(&args.thread_id) {
            Some(runs) => runs.update_session(args),
            None => self.refuse_read_only(cx),
        }
        cx.notify();
    }

    pub(super) fn delete_session(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_session_menu();
        // A cloud session goes with its machine, so no machine stays behind asleep where nobody sees it.
        if let Some(machine) = self.cloud_machine_for(&id) {
            self.end_cloud(&id, &machine, End::Delete, false, window, cx);
            return;
        }
        self.delete_session_on_runner(id, false, window, cx);
    }

    pub(super) fn delete_session_on_runner(
        &mut self,
        id: String,
        discard_uncommitted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(runs) = self.runs(&id) else {
            self.refuse_read_only(cx);
            cx.notify();
            return;
        };
        // The row starts to leave now, not when the call answers (`row_exit.rs`).
        let title = self
            .session_by_id(&id)
            .map(|session| session.title.clone())
            .unwrap_or_default();
        self.sidebar.edit(cx, |sidebar, cx| {
            sidebar
                .row_exits
                .start(&id, row_exit::Leave::Delete, std::time::Instant::now());
            cx.notify();
        });
        let answer = runs.call(
            "wb_thread_delete",
            serde_json::json!({
                "threadId": id,
                "discardUncommitted": discard_uncommitted,
                "offerDiscardUncommitted": !discard_uncommitted,
            }),
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer
                .await
                .unwrap_or_else(|_| Err("The command's answer was lost.".to_string()));
            let shown = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(value) => {
                        if matches!(&this.view, View::Code(open) if open.id == id) {
                            this.open_new_code(window, cx);
                        }
                        let text = value
                            .as_str()
                            .map_or_else(|| row_exit::deleted_text(&title), str::to_owned);
                        this.show_notice(text, None, row_exit::DELETED_STAY, cx);
                    }
                    Err(error) => {
                        let reduced = cx.reduce_motion();
                        this.sidebar.edit(cx, |sidebar, cx| {
                            sidebar.row_exits.bring_back(&id, std::time::Instant::now(), reduced);
                            cx.notify();
                        });
                        if !discard_uncommitted
                            && error == nexus_workbench::api::WORKTREE_DELETE_CONFIRMATION_REQUIRED
                            && this.session_by_id(&id).is_some()
                        {
                            this.show_delete_warning(id, title, cx);
                        } else {
                            this.show_notice(
                                row_exit::delete_failed_text(&title, &error),
                                None,
                                nexus_desktop_core::notice::NOTICE,
                                cx,
                            );
                        }
                    }
                }
                this.refresh_code(cx);
                cx.notify();
            });
            if let Err(error) = shown {
                eprintln!("nexus-desktop-gpui: the delete's answer had no window: {error}");
            }
        })
        .detach();
        cx.notify();
    }

    /// Deletes `ids` after the select bar's one confirmation, with no further question: local sessions discard their
    /// worktrees' changes, cloud ones go with their machines. One notice answers for them all (`bulk_delete.rs`).
    pub(super) fn delete_confirmed(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        use super::bulk_delete::{self, Deleted};
        let mut done = Vec::new();
        let mut answers = Vec::new();
        let mut read_only = false;
        for id in ids {
            let (machine, answer) = if let Some(machine) = self.cloud_machine_for(&id) {
                if self.cloud_ui.ending.holds(&machine) {
                    continue;
                }
                let answer = bulk_delete::cloud_delete(machine.clone(), Ending::wait(cx));
                (Some(machine), answer)
            } else if let Some(runs) = self.runs(&id) {
                (None, bulk_delete::runner_delete(&runs, &id))
            } else {
                read_only = true;
                continue;
            };
            let title = self
                .session_by_id(&id)
                .map(|session| session.title.clone())
                .unwrap_or_default();
            done.push(Deleted {
                id,
                title,
                machine,
                answer: Ok(None),
            });
            answers.push(answer);
        }
        if read_only {
            self.refuse_read_only(cx);
        }
        // The rows start to leave now, not when the calls answer (`row_exit.rs`).
        for machine in done.iter().filter_map(|d| d.machine.as_deref()) {
            Ending::start(self, machine, End::Delete, window, cx);
        }
        let leaving: Vec<String> = done
            .iter()
            .filter(|d| d.machine.is_none())
            .map(|d| d.id.clone())
            .collect();
        self.sidebar.edit(cx, |sidebar, cx| {
            let now = std::time::Instant::now();
            for id in &leaving {
                sidebar.row_exits.start(id, row_exit::Leave::Delete, now);
            }
            cx.notify();
        });
        cx.notify();
        if done.is_empty() {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let done = bulk_delete::answered(done, answers).await;
            let shown = this.update_in(cx, |this, window, cx| this.deletes_answered(&done, window, cx));
            if let Err(error) = shown {
                eprintln!("nexus-desktop-gpui: the deletes' answer had no window: {error}");
            }
        })
        .detach();
    }

    /// A confirmed batch answered: the rows that failed come back, and one notice says what happened.
    fn deletes_answered(&mut self, done: &[super::bulk_delete::Deleted], window: &mut Window, cx: &mut Context<Self>) {
        let back = super::bulk_delete::brought_back(done);
        let reduced = cx.reduce_motion();
        self.sidebar.edit(cx, |sidebar, cx| {
            let now = std::time::Instant::now();
            for id in &back {
                sidebar.row_exits.bring_back(id, now, reduced);
            }
            cx.notify();
        });
        let mut cloud_gone = false;
        for deleted in done {
            if let (Some(machine), Err(_)) = (&deleted.machine, &deleted.answer) {
                Ending::stayed(self, machine, cx);
            }
        }
        for deleted in done.iter().filter(|deleted| deleted.answer.is_ok()) {
            if let Some(machine) = &deleted.machine {
                Ending::gone(self, machine, &deleted.id, window, cx);
                cloud_gone = true;
            } else if matches!(&self.view, View::Code(open) if open.id == deleted.id) {
                self.open_new_code(window, cx);
            }
        }
        if cloud_gone {
            self.machines_changed(cx);
        }
        let (text, failed) = super::bulk_delete::batch_notice(done);
        let stay = if failed {
            nexus_desktop_core::notice::NOTICE
        } else {
            row_exit::DELETED_STAY
        };
        self.show_notice(text, None, stay, cx);
        self.refresh_code(cx);
        cx.notify();
    }

    /// Edit the session's title in its row: Enter keeps it, leaving the field (or an empty title) drops it.
    pub(super) fn start_rename(&mut self, id: &str, in_title: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_anchor_handle(id, in_title).is_none() {
            self.remember_session_anchor(id, in_title, cx);
        }
        self.overlay.close_session_menu();
        if self.runner.is_none() {
            self.refuse_read_only(cx);
            cx.notify();
            return;
        }
        let title = self
            .session_by_id(id)
            .map(|session| session.title.clone())
            .or_else(|| self.cloud_stand_in(id).map(|session| session.title))
            .unwrap_or_default();
        self.open_rename(
            RenameTarget::Session {
                id: id.to_string(),
                in_title,
            },
            title,
            window,
            cx,
        );
    }

    /// Edit a chat row's title in place: Enter keeps it, a click outside (or an empty title) drops it.
    pub(super) fn begin_rename(&mut self, id: String, title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_rename(RenameTarget::ChatRow(id), title, window, cx);
    }

    fn open_rename(&mut self, target: RenameTarget, title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_session_menu();
        self.overlay.close_row_menu();
        if matches!(target, RenameTarget::ChatRow(_)) {
            self.session_anchor = None;
        }
        self.rename = Some(RenameSlot::open(target, title, window, cx));
        cx.notify();
    }

    /// A rename form's answer. A form that is no longer the open one is ignored.
    pub(super) fn on_rename_event(
        &mut self,
        form: &Entity<RenameForm>,
        event: RenameEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.rename.as_ref().is_none_or(|open| &open.form != form) {
            return;
        }
        let Some(open) = self.rename.take() else {
            return;
        };
        match (event, open.target) {
            (RenameEvent::Submit { title }, RenameTarget::ChatTitle) => {
                if !title.is_empty()
                    && title != self.open_chat.head(cx).title().as_ref()
                    && let Some(id) = self.open_chat.head(cx).id().map(String::from)
                {
                    self.rename_chat(id, title, cx);
                }
            }
            (RenameEvent::Submit { title }, target) => {
                self.restore_session_anchor(window, cx);
                if !title.is_empty() {
                    match target {
                        RenameTarget::ChatRow(id) => {
                            self.rename_chat(id, title, cx);
                            return;
                        }
                        RenameTarget::BotRow(id) => super::sidebar_bot_menu::BotMenu::rename_bot(self, &id, &title, cx),
                        RenameTarget::Session { id, .. } => self.change_session(
                            UpdateArgs {
                                thread_id: id,
                                title: Some(title),
                                ..UpdateArgs::default()
                            },
                            cx,
                        ),
                        RenameTarget::ChatTitle => {}
                    }
                }
            }
            (RenameEvent::Cancel, target) => {
                if target.is_row() {
                    self.session_anchor = None;
                }
            }
        }
        cx.notify();
    }
}

/// The session's pull requests before its state (canon `session_row` `pr`): the [`pull_mark`] of all of them at 14px
/// (`nexus_pull_requests::aggregate`, so one merged among open ones never reads as done). The row shows no count: with
/// several, the tooltip says how many are open, and the row's card lists every one in words.
fn pull_marks(thread_id: &str, pulls: &nexus_pull_requests::aggregate::Aggregate, palette: Palette) -> AnyElement {
    let mark = pull_mark(
        SharedString::from(format!("session-pull-{thread_id}")),
        &pulls.lead,
        14.,
        palette,
    );
    let tip = pulls.count_text();
    let selector = format!("session-pulls-{thread_id}");
    h_flex()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .flex_none()
        .items_center()
        .gap(px(4.))
        .child(mark)
        .when_some(tip, |marks, tip| {
            marks.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        })
        .into_any_element()
}

/// Show a red dot for failed checks or a conflict on an open pull request.
/// Running and passing checks leave the pull request's own icon intact.
pub(crate) fn checks_failed(pull: &nexus_pull_requests::pull_request::PullRequestStatus) -> bool {
    pull.state == "OPEN" && (nexus_pull_requests::chip::tally(pull).failed > 0 || pull.mergeable == "CONFLICTING")
}

/// A pull request's mark wherever a session shows it (its sidebar row, its hover card): the state's icon in the
/// state's hue ([`pull_color`]), and a red failure dot that takes the place of the icon's head node (its bottom-right
/// circle). The dot is centred on that node and a little larger, so it covers it whole and the stem runs into it: an
/// offset dot left a sliver of the node beside it and read as two circles stacked. Approved keeps the pull request's
/// own icon: a check would read as the row's state.
pub(crate) fn pull_mark(
    id: SharedString,
    pull: &nexus_pull_requests::pull_request::PullRequestStatus,
    size: f32,
    palette: Palette,
) -> AnyElement {
    use nexus_pull_requests::badge::Badge;
    let badge = Badge::of(pull);
    let icon = match badge {
        Badge::Approved => Lucide::GitPullRequest,
        badge => pull_icon(badge),
    };
    let dot = checks_failed(pull).then(|| {
        // Lucide draws the head node at (18, 18) of 24 with radius 3 and a 2-unit stroke: 4.7px across at 14px. The
        // dot is 6px there (5px at 12px), so it hides the node's stroke on every side.
        let across = (size * 3. / 7.).round();
        let centre = size * 18. / 24.;
        div()
            .absolute()
            .left(px(centre - across / 2.))
            .top(px(centre - across / 2.))
            .size(px(across))
            .rounded_full()
            .bg(pull_color(Badge::Closed, palette))
    });
    div()
        .id(id)
        .relative()
        .flex_none()
        .size(px(size))
        .child(glyph(icon, pull_color(badge, palette)).size(px(size)))
        .children(dot)
        .into_any_element()
}

/// A menu's groups in order, with one `sep` between two groups that have rows. A group with no rows leaves no line.
pub(super) fn with_separators<T>(groups: impl IntoIterator<Item = Vec<T>>, mut sep: impl FnMut() -> T) -> Vec<T> {
    let mut rows = Vec::new();
    for group in groups.into_iter().filter(|group| !group.is_empty()) {
        if !rows.is_empty() {
            rows.push(sep());
        }
        rows.extend(group);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::{checks_failed, delete_body, delete_title, with_separators};

    #[test]
    fn a_line_parts_groups_with_rows_and_no_group_leaves_two_lines() {
        let rows = with_separators(
            [
                vec![],
                vec!["open"],
                vec![],
                vec!["rename", "pin"],
                vec!["delete"],
                vec![],
            ],
            || "|",
        );
        assert_eq!(rows, ["open", "|", "rename", "pin", "|", "delete"]);
        assert!(with_separators(Vec::<Vec<&str>>::new(), || "|").is_empty());
    }
    use nexus_pull_requests::pull_request::{Check, PullRequestStatus};

    fn pull(state: &str, mergeable: &str, checks: &[&str]) -> PullRequestStatus {
        PullRequestStatus {
            number: 42,
            title: "Sample".into(),
            url: "https://github.com/example/repo/pull/42".into(),
            draft: false,
            state: state.into(),
            checks: checks
                .iter()
                .enumerate()
                .map(|(ix, state)| Check {
                    name: format!("check-{ix}"),
                    state: (*state).into(),
                    url: None,
                })
                .collect(),
            review_decision: None,
            reviews: vec![],
            mergeable: mergeable.into(),
            host: nexus_workbench::source_host::Host::GitHub,
            head_branch: String::new(),
            base_branch: String::new(),
            comments: vec![],
        }
    }

    #[test]
    fn the_checks_dot_only_shows_failures_and_conflicts_on_open_pull_requests() {
        assert!(!checks_failed(&pull("OPEN", "MERGEABLE", &[])));
        assert!(!checks_failed(&pull("OPEN", "MERGEABLE", &["success", "skipped"])));
        assert!(!checks_failed(&pull("OPEN", "MERGEABLE", &["success", "pending"])));
        assert!(!checks_failed(&pull("OPEN", "MERGEABLE", &["in_progress"])));
        assert!(checks_failed(&pull("OPEN", "MERGEABLE", &["pending", "failure"])));
        assert!(checks_failed(&pull("OPEN", "CONFLICTING", &["success"])));
        assert!(!checks_failed(&pull("MERGED", "MERGEABLE", &["failure"])));
        assert!(!checks_failed(&pull("CLOSED", "CONFLICTING", &["pending"])));
    }

    #[test]
    fn the_delete_dialog_names_the_session_and_what_stays() {
        assert_eq!(delete_title("Fix flake"), "Delete \u{201c}Fix flake\u{201d}?");
        assert!(!delete_body(false).contains("machine"));
        assert!(delete_body(true).contains("its cloud machine"));
    }
}
