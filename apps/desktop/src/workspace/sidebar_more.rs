//! The sidebar's More place, last under Artifacts: a menu of the sidebar's less used tools, so they need no row of
//! their own. Today it holds Find a session, the filter that narrows the list (`sidebar_filter.rs`, also `/`), and New
//! section, a section under all the others with its name to type (`sidebar_sections.rs`). Find only narrows: picking
//! sessions starts from a session's ⋯ menu (Select) or Ctrl-click (`sidebar_select.rs`). The menu's state and its row's
//! drawing are the sidebar crate's (`more.rs`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::prelude::*;
use gpui_kit::*;
pub(super) use nexus_desktop_sidebar::more::MoreMenu;
use nexus_desktop_sidebar::more::more_item;

use super::code_dock::menu_box;
use super::sidebar::{ROW, ROW_TEXT, Sidebar, SidebarEvent, place_row, shortcut_hint};
use super::sidebar_filter::Scope;
use crate::i18n::tr;
use crate::palette::Palette;

impl Sidebar {
    /// The More place and, while open, its menu under it.
    pub(super) fn render_more_row(&self, palette: Palette) -> AnyElement {
        let open = self.more.is_open();
        let menu = open.then(|| {
            let body = menu_box("sidebar-more-menu", crate::tokens::menu::MIN_WIDTH, palette)
                .text_size(px(ROW_TEXT))
                .child(
                    more_item("sidebar-more-find", Lucide::ListFilter, tr("Find a session"), palette)
                        .child(shortcut_hint("/", palette))
                        .on_click(self.on(|sb, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            sb.more.close();
                            sb.open_filter_scope(Scope::Sidebar, window, cx);
                        })),
                )
                .child(
                    more_item("sidebar-more-new-section", Lucide::ListPlus, tr("New section"), palette).on_click(
                        self.on(|sb, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            sb.more.close();
                            cx.notify();
                            cx.emit(SidebarEvent::NewSection);
                        }),
                    ),
                )
                .on_mouse_down_out(self.on(|sb, _: &MouseDownEvent, _, cx| {
                    sb.more.close();
                    cx.notify();
                }));
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(0.), px(2.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(body),
            )
            .with_priority(1)
        });
        div()
            .relative()
            .child(
                place_row("sidebar-more", Lucide::Ellipsis, tr("More"), open, palette)
                    // On mouse down, and only while the menu is as it was drawn (`MenuTrigger`): the click that
                    // closed it by landing outside does not open it again.
                    .on_mouse_down(
                        MouseButton::Left,
                        self.on(move |sb, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if sb.more.press(open) {
                                cx.notify();
                            }
                        }),
                    ),
            )
            .children(menu.map(|menu| div().absolute().top(px(ROW)).left_0().child(menu)))
            .into_any_element()
    }

    /// Esc closes the More menu first. Whether it was open.
    pub(super) fn close_more(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.more.close() {
            return false;
        }
        cx.notify();
        true
    }
}
