//! A bot's "…" menu in its sidebar row, with the session menu's trigger, look and delete confirm. The rows come from
//! `bots_menu::offer`: Rename and Pause or Resume, a divider, then Delete…; Open alone for a company bot the person
//! can't change. "…" takes the state mark's place on hover and while the menu is open, and a right-click opens the same
//! menu. Rename edits the name in place (`rename_form.rs`). Delete asks on the menu's own page, then the row leaves
//! (`row_exit.rs`) while Gateway answers; a failed delete brings it back with a notice.

use std::time::Instant;

use crate::workspace::MenuTrigger;
use crate::workspace::menu_item_hover;
use crate::workspace::overlay::{Overlay, OverlaySlot};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::Bot;

use super::code_dock::menu_box;
use super::rename_form::{RenameSlot, RenameTarget};
use super::row_exit;
use super::sidebar::{ROW, ROW_TEXT, small_button};
use super::{View, Workspace};
use crate::models::bots::{Bots, BotsEvent};
use crate::models::bots_menu::{self, Row};
use crate::motion;
use crate::palette::Palette;

/// The bot whose row menu is open, and whether it shows the delete confirm.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct BotMenu {
    pub id: String,
    pub confirm: bool,
}

/// The menu's window-side behavior, as associated fns taking the window, so the feature stays out of `impl Workspace`.
impl BotMenu {
    /// The window follows its bots' deletes: a deleted bot's row is gone and its page closes, and a failed delete
    /// brings the row back, each with a notice.
    pub(super) fn follow_bots(bots: &Entity<Bots>, window: &mut Window, cx: &mut Context<Workspace>) -> Subscription {
        cx.subscribe_in(bots, window, |this, _, event: &BotsEvent, window, cx| match event {
            BotsEvent::Deleted { id, name } => {
                this.sidebar.edit(cx, |sidebar, cx| {
                    sidebar.row_exits.clear(id);
                    cx.notify();
                });
                if matches!(&this.view, View::Bot(page) if page.read(cx).id() == id) {
                    this.open_new_code(window, cx);
                }
                this.show_notice(row_exit::deleted_text(name), None, row_exit::DELETED_STAY, cx);
            }
            BotsEvent::DeleteFailed { id, error } => {
                let reduced = cx.reduce_motion();
                this.sidebar.edit(cx, |sidebar, cx| {
                    sidebar.row_exits.bring_back(id, Instant::now(), reduced);
                    cx.notify();
                });
                let name = Self::bot_name(this, id, cx);
                this.show_notice(
                    row_exit::delete_failed_text(&name, error),
                    None,
                    nexus_desktop_core::notice::NOTICE,
                    cx,
                );
            }
            _ => {}
        })
    }

    fn bot_name(ws: &Workspace, id: &str, cx: &App) -> String {
        ws.org_scope
            .bots
            .as_ref()
            .and_then(|bots| bots.read(cx).bot(id).map(|bot| bot.name.clone()))
            .unwrap_or_default()
    }

    /// Open bot `id`'s row menu, or close it when it is open.
    fn toggle_bot_menu(ws: &mut Workspace, id: &str, cx: &mut Context<Workspace>) {
        if ws.overlay.bot_menu().is_some_and(|menu| menu.id == id) {
            ws.overlay.close_bot_menu();
        } else {
            ws.open_overlay(Overlay::BotMenu(BotMenu {
                id: id.to_string(),
                confirm: false,
            }));
        }
        cx.notify();
    }

    /// A bot row's tail: its state `mark`, with "…" over it on hover (`group`) and while its menu is open. Both keep
    /// their layout, so a hover changes only what paints, as the session rows do.
    pub(super) fn bot_row_tail(
        ws: &Workspace,
        bot: &Bot,
        group: SharedString,
        mark: AnyElement,
        palette: Palette,
        cx: &mut Context<Workspace>,
    ) -> AnyElement {
        let menu_open = ws.overlay.bot_menu().is_some_and(|menu| menu.id == bot.id);
        let more = small_button(
            SharedString::from(format!("bot-more-{}", bot.id)),
            Lucide::Ellipsis,
            palette,
        )
        .debug_selector({
            let selector = format!("bot-more-{}", bot.id);
            move || selector.clone()
        })
        .menu_trigger(
            menu_open,
            cx,
            {
                let id = bot.id.clone();
                move |this| this.overlay.bot_menu().is_some_and(|menu| menu.id == id)
            },
            {
                let id = bot.id.clone();
                move |this, _, cx| Self::toggle_bot_menu(this, &id, cx)
            },
        );
        h_flex()
            .relative()
            .flex_none()
            .h_full()
            .items_center()
            .justify_end()
            .child(
                div()
                    .flex()
                    .when(menu_open, |slot| slot.opacity(0.))
                    .group_hover(group.clone(), |style| style.opacity(0.))
                    .child(mark),
            )
            .child(
                div()
                    .absolute()
                    .right(px(-3.))
                    .top_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .when(!menu_open, |slot| {
                        slot.invisible().group_hover(group, |style| style.visible())
                    })
                    .child(more),
            )
            .into_any_element()
    }

    /// A right-click on bot `id`'s row opens its menu, as on a session's row.
    pub(super) fn open_bot_menu_listener(
        id: &str,
        cx: &mut Context<Workspace>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        let id = id.to_string();
        cx.listener(move |this: &mut Workspace, _: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            this.open_overlay(Overlay::BotMenu(BotMenu {
                id: id.clone(),
                confirm: false,
            }));
            cx.notify();
        })
    }

    /// Bot `id`'s row while its name is renamed in place: the field. None otherwise.
    pub(super) fn bot_rename_row(
        ws: &Workspace,
        id: &str,
        palette: Palette,
        cx: &mut Context<Workspace>,
    ) -> Option<AnyElement> {
        let form = ws.rename.as_ref().and_then(|open| open.bot_row(id))?;
        Some(
            h_flex()
                .h(px(ROW))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(crate::tokens::radius::CONTROL))
                .bg(palette.selected)
                .text_size(px(ROW_TEXT))
                .on_mouse_down_out(cx.listener(|this: &mut Workspace, _: &MouseDownEvent, _, cx| {
                    this.rename = None;
                    cx.notify();
                }))
                .child(div().flex_1().min_w(px(0.)).child(form.clone()))
                .into_any_element(),
        )
    }

    /// A rename's Enter on bot `id`'s field: send the new name, when there is one.
    pub(super) fn rename_bot(ws: &mut Workspace, id: &str, title: &str, cx: &mut Context<Workspace>) {
        let Some(bots) = ws.org_scope.bots.clone() else {
            return;
        };
        let old = bots.read(cx).bot(id).map(|bot| bot.name.clone()).unwrap_or_default();
        if let Some(name) = bots_menu::new_name(title, &old) {
            bots.update(cx, |bots, cx| bots.rename(id, name, cx));
        }
    }

    /// Delete bot `id`: its row starts to leave now, not when Gateway answers.
    fn delete_bot(ws: &mut Workspace, id: &str, cx: &mut Context<Workspace>) {
        ws.overlay.close_bot_menu();
        let Some(bots) = ws.org_scope.bots.clone() else {
            return;
        };
        ws.sidebar.edit(cx, |sidebar, cx| {
            sidebar.row_exits.start(id, row_exit::Leave::Delete, Instant::now());
            cx.notify();
        });
        bots.update(cx, |bots, cx| bots.delete(id, cx));
        cx.notify();
    }

    /// Bot `bot`'s row menu, under its "…", while it is open or leaving (`motion::presence_of`).
    pub(super) fn render_bot_menu(
        ws: &Workspace,
        bot: &Bot,
        palette: Palette,
        cx: &mut Context<Workspace>,
    ) -> Option<AnyElement> {
        let open = ws
            .overlay
            .bot_menu()
            .filter(|menu| menu.id == bot.id)
            .map(|menu| menu.confirm);
        let (phase, confirm) = motion::presence_of(format!("bot-menu-{}", bot.id), open, cx)?;
        let body = if confirm {
            Self::bot_confirm(ws, bot, palette, cx)
        } else {
            Self::bot_menu_rows(ws, bot, palette, cx)
        };
        Some(
            div()
                .absolute()
                .right_0()
                .top(px(ROW))
                .child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .offset(point(px(-1.), px(4.)))
                            .snap_to_window_with_margin(px(8.))
                            .child(phase.menu("bot-menu", -4., body)),
                    )
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }

    /// The menu's box: the session menu's, closed by a press outside.
    fn bot_menu_box(bot: &Bot, width: f32, palette: Palette, cx: &mut Context<Workspace>) -> Stateful<Div> {
        menu_box(SharedString::from(format!("bot-menu-{}", bot.id)), width, palette)
            .text_size(px(ROW_TEXT))
            .on_mouse_down_out(cx.listener(|this: &mut Workspace, _: &MouseDownEvent, _, cx| {
                this.overlay.close_bot_menu();
                cx.notify();
            }))
    }

    fn bot_menu_rows(ws: &Workspace, bot: &Bot, palette: Palette, cx: &mut Context<Workspace>) -> Stateful<Div> {
        let Some(bots) = ws.org_scope.bots.clone() else {
            return Self::bot_menu_box(bot, crate::tokens::menu::MIN_WIDTH, palette, cx);
        };
        let toggling = *bots.read(cx).toggling(&bot.id) == crate::models::bots::WriteState::Sending;
        let groups = bots_menu::offer(bot, ws.org_admin(cx), false);
        let groups: Vec<Vec<AnyElement>> = groups
            .into_iter()
            .map(|group| {
                group
                    .into_iter()
                    .map(|item| {
                        let (key, label) = match item.row {
                            Row::Open => ("open", "Open"),
                            Row::Rename => ("rename", "Rename"),
                            Row::Pause => ("pause", "Pause"),
                            Row::Resume => ("resume", "Resume"),
                            Row::Delete => ("delete", "Delete\u{2026}"),
                        };
                        // Pause and Resume dim while one is sent, from here or the page's head.
                        let blocked = item
                            .blocked
                            .or_else(|| (toggling && matches!(item.row, Row::Pause | Row::Resume)).then_some(""));
                        let row = menu_item(&bot.id, key, label, item.row == Row::Delete, palette);
                        match blocked {
                            Some(reason) => row
                                .opacity(0.45)
                                .cursor_default()
                                .when(!reason.is_empty(), |row| {
                                    row.tooltip(move |window, cx| Tooltip::new(reason).build(window, cx))
                                })
                                .into_any_element(),
                            None => row
                                .on_click(Self::bot_row_click(bot, item.row, &bots, cx))
                                .into_any_element(),
                        }
                    })
                    .collect()
            })
            .collect();
        let sep = || {
            div()
                .h(px(1.))
                .mx(px(4.))
                .my(px(3.))
                .bg(palette.menu_ring())
                .into_any_element()
        };
        Self::bot_menu_box(bot, crate::tokens::menu::MIN_WIDTH, palette, cx)
            .children(super::session_menu::with_separators(groups, sep))
    }

    /// What a click on `row` does.
    fn bot_row_click(
        bot: &Bot,
        row: Row,
        bots: &Entity<Bots>,
        cx: &mut Context<Workspace>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let (id, name, bots) = (bot.id.clone(), bot.name.clone(), bots.clone());
        cx.listener(move |this: &mut Workspace, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            match row {
                Row::Open => {
                    this.overlay.close_bot_menu();
                    this.open_bot(&id, cx);
                }
                Row::Rename => {
                    this.overlay.close_bot_menu();
                    this.session_anchor = None;
                    this.rename = Some(RenameSlot::open(
                        RenameTarget::BotRow(id.clone()),
                        name.clone(),
                        window,
                        cx,
                    ));
                }
                Row::Pause | Row::Resume => {
                    this.overlay.close_bot_menu();
                    bots.update(cx, |bots, cx| bots.set_paused(&id, row == Row::Pause, cx));
                }
                Row::Delete => {
                    if let Some(menu) = this.overlay.bot_menu_mut() {
                        menu.confirm = true;
                    }
                }
            }
            cx.notify();
        })
    }

    /// The confirm page: "Delete “name”?", what Delete does to it, then Cancel and Delete, as the session menu's.
    fn bot_confirm(ws: &Workspace, bot: &Bot, palette: Palette, cx: &mut Context<Workspace>) -> Stateful<Div> {
        let newest = ws
            .org_scope
            .bots
            .as_ref()
            .and_then(|bots| bots.read(cx).runs(&bot.id).ready().and_then(|runs| runs.first()))
            .map(|run| run.status);
        let org = ws.org_scope.account(cx).map(|account| account.org_name.clone());
        let text = bots_menu::confirm_text(bot, newest, org.as_deref());
        let id = bot.id.clone();
        Self::bot_menu_box(bot, crate::tokens::menu::CONFIRM_WIDTH, palette, cx)
            .child(
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .text_color(palette.foreground)
                    .child(bots_menu::confirm_title(&bot.name)),
            )
            .child(div().px(px(8.)).pb(px(6.)).text_color(palette.muted).child(text))
            .child(
                h_flex()
                    .px(px(4.))
                    .pb(px(4.))
                    .gap(px(6.))
                    .justify_end()
                    .child(
                        menu_item(&id, "keep-it", "Cancel", false, palette).on_click(cx.listener(
                            |this: &mut Workspace, _, _, cx| {
                                cx.stop_propagation();
                                this.overlay.close_bot_menu();
                                cx.notify();
                            },
                        )),
                    )
                    .child(menu_item(&id, "delete-it", "Delete", true, palette).on_click({
                        let id = id.clone();
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            Self::delete_bot(this, &id, cx);
                        })
                    })),
            )
    }
}

/// One menu row, as the session menu's: 30px, the row text, red for Delete.
fn menu_item(id: &str, key: &str, label: &'static str, danger: bool, palette: Palette) -> Stateful<Div> {
    let selector = format!("bot-{key}-{id}");
    h_flex()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .h(px(30.))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|style| menu_item_hover(style, palette))
        .when(danger, |row| row.text_color(palette.destructive))
        .child(div().flex_1().truncate().child(label))
}
