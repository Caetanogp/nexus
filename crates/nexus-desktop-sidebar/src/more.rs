//! The sidebar's More place, last under Artifacts: a menu of the sidebar's less used tools, so they need no row of
//! their own. Today it holds Find a session, the filter that narrows the list (`filter.rs`, also `/`), and New section,
//! a section under all the others with its name to type (the app's `sidebar_sections.rs`). Find only narrows: picking
//! sessions starts from a session's ⋯ menu (Select) or Ctrl-click (the app's `sidebar_select.rs`). Under a divider,
//! Resources opens the page of what sessions hold on this computer (`nexus-desktop-resources`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::i18n::tr;
use nexus_desktop_ui::menu::menu_item_hover;
use nexus_desktop_ui::menu::{menu_box, menu_divider};
use nexus_desktop_ui::motion::{self, HoverFade as _};
use nexus_desktop_ui::palette::Palette;

use crate::filter::Scope;
use crate::rows::{ROW, ROW_TEXT, place_row, shortcut_hint};
use crate::view::{Sidebar, SidebarEvent};

/// The More menu is open under its row.
#[derive(Default)]
pub struct MoreMenu {
    open: bool,
}

impl MoreMenu {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Closes the menu: one of its rows was picked, a click landed outside, or Esc. Whether it was open.
    pub fn close(&mut self) -> bool {
        std::mem::replace(&mut self.open, false)
    }

    /// A press on the More row, with the menu `drawn` open or closed as it was last drawn (`MenuTrigger`): it flips
    /// only while the menu still is as drawn, so the click that closed it by landing outside does not open it again.
    /// Whether it changed.
    pub fn press(&mut self, drawn: bool) -> bool {
        if self.open != drawn {
            return false;
        }
        self.open = !drawn;
        true
    }
}

/// Resources' hint: "4 running" while agents work on this computer, nothing when none do, so the menu stays quiet.
pub fn running_hint(working: usize) -> Option<String> {
    (working > 0).then(|| format!("{working} running"))
}

/// A row of the More menu: its icon and label.
pub fn more_item(id: &'static str, icon: Lucide, label: SharedString, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .h(px(30.))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(move |style| menu_item_hover(style, palette))
        .hover_fade()
        .child(glyph(icon, palette.icon).size(px(16.)))
        .child(div().flex_1().truncate().child(label))
}

impl Sidebar {
    /// The More place and, while open, its menu under it. `working`: the agents at work on this computer now, which
    /// Resources' hint counts. The menu comes and goes as every menu does (`motion::presence`), in the view of `cx`.
    pub fn render_more_row<V: 'static>(&self, palette: Palette, working: usize, cx: &mut Context<V>) -> AnyElement {
        let open = self.more.is_open();
        let menu = motion::presence("sidebar-more-menu", open, cx).map(|phase| {
            let body = menu_box("sidebar-more-menu", nexus_desktop_ui::tokens::menu::MIN_WIDTH, palette)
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
                // Under a divider: it opens a page instead of acting on the list (board M1).
                .child(menu_divider(palette))
                .child(
                    more_item("sidebar-more-resources", Lucide::Gauge, tr("Resources"), palette)
                        .children(running_hint(working).map(|hint| {
                            div()
                                .flex_none()
                                .debug_selector(|| "sidebar-more-resources-hint".into())
                                .text_size(px(12.))
                                .text_color(palette.faint)
                                .child(hint)
                        }))
                        .on_click(self.on(|sb, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            sb.more.close();
                            cx.notify();
                            cx.emit(SidebarEvent::OpenResources);
                        })),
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
                    .child(phase.menu("sidebar-more-menu", -4., body)),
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
    pub fn close_more(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.more.close() {
            return false;
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{MoreMenu, running_hint};

    #[test]
    fn the_resources_hint_counts_working_agents_and_is_quiet_at_none() {
        assert_eq!(running_hint(0), None);
        assert_eq!(running_hint(4).as_deref(), Some("4 running"));
    }

    #[test]
    fn a_press_opens_and_closes_only_while_the_menu_is_as_drawn() {
        let mut more = MoreMenu::default();
        assert!(more.press(false));
        assert!(more.is_open());
        // The outside click closed it before the row's own press arrives: that press, drawn open, opens nothing.
        assert!(more.close());
        assert!(!more.press(true));
        assert!(!more.is_open());
        assert!(!more.close());
    }
}
