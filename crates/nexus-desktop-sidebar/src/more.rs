//! The sidebar's More place, last under Artifacts: whether its menu is open, and the drawing of one of its rows. The
//! app's `workspace/sidebar_more.rs` draws the place and its menu and runs Find a session and New section.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::menu::menu_item_hover;
use nexus_desktop_ui::palette::Palette;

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
        .child(glyph(icon, palette.icon).size(px(16.)))
        .child(div().flex_1().truncate().child(label))
}

#[cfg(test)]
mod tests {
    use super::MoreMenu;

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
