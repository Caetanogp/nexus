//! The rows of the session menu's Move to section page, drawn here: the project first, with a folder and
//! "No section" on its right, since picking it files the session in no section; then the sections, in a list that
//! scrolls once they pass `SHOWN_SECTIONS`; then New section. The project row and New section stay put while the
//! sections scroll between them.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::project_groups::Section;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::menu::menu_item_hover;
use nexus_desktop_ui::palette::Palette;

/// The project row's note: picking it files the session in no section.
pub const NO_SECTION: &str = "No section";

/// The sections the menu shows before its list scrolls: a long list keeps the project row and New section in reach.
pub const SHOWN_SECTIONS: usize = 7;

/// A row's height in these menus, as the session menu's rows.
const ROW_HEIGHT: f32 = 30.;

/// The gap between the list's rows, as `menu_box`'s.
const ROW_GAP: f32 = 1.;

/// How far down the sections' list starts when the menu opens: far enough that the checked section shows as its last
/// row, else at the top. Every row is `ROW_HEIGHT` tall, so this is known before the list is drawn; gpui's
/// `scroll_to_item` is not, as it does nothing on a list's first frame.
pub fn scroll_top(sections: &[Section], current: Option<&str>) -> f32 {
    let Some(at) = current.and_then(|current| sections.iter().position(|section| section.id == current)) else {
        return 0.;
    };
    let bottom = (at + 1) as f32 * ROW_HEIGHT + at as f32 * ROW_GAP;
    (bottom - list_max_height()).max(0.)
}

/// Opens the sections' list on `scroll_top`. The list clamps it to its own end when drawn.
pub fn open_on(scroll: &ScrollHandle, sections: &[Section], current: Option<&str>) {
    scroll.set_offset(point(px(0.), px(-scroll_top(sections, current))));
}

/// The tallest the sections' list grows before it scrolls: `SHOWN_SECTIONS` rows and the gaps between them.
pub fn list_max_height() -> f32 {
    let rows = SHOWN_SECTIONS as f32;
    rows * ROW_HEIGHT + (rows - 1.) * ROW_GAP
}

/// A row of these menus: its icon, its name, a muted note on the right, and a check when it is the current one.
pub fn choice_row(
    selector: String,
    icon: Lucide,
    name: SharedString,
    note: Option<&'static str>,
    picked: bool,
    palette: Palette,
) -> Stateful<Div> {
    h_flex()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .w_full()
        .flex_none()
        .h(px(ROW_HEIGHT))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|style| menu_item_hover(style, palette))
        .child(glyph(icon, palette.icon).size(px(16.)).flex_none())
        .child(div().flex_1().min_w(px(0.)).truncate().child(name))
        .when_some(note, |row, note| {
            row.child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(note),
            )
        })
        .when(picked, |row| {
            row.child(glyph(Lucide::Check, palette.foreground).size(px(14.)).flex_none())
        })
}

/// The project's row: picking it files the session in no section, which its note says.
pub fn project_row(selector: String, project: SharedString, picked: bool, palette: Palette) -> Stateful<Div> {
    choice_row(selector, Lucide::Folder, project, Some(NO_SECTION), picked, palette)
}

/// A section's row.
pub fn section_row(selector: String, name: SharedString, picked: bool, palette: Palette) -> Stateful<Div> {
    choice_row(selector, Lucide::Rows3, name, None, picked, palette)
}

/// The New section row.
pub fn new_section_row(selector: String, label: SharedString, palette: Palette) -> Stateful<Div> {
    choice_row(selector, Lucide::ListPlus, label, None, false, palette)
}

/// The sections' rows, in a list that scrolls past `SHOWN_SECTIONS` rows, on `scroll` so the menu can bring the
/// checked one into view when it opens.
pub fn section_list(
    selector: String,
    rows: impl IntoIterator<Item = Stateful<Div>>,
    scroll: &ScrollHandle,
) -> Stateful<Div> {
    v_flex()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .flex_none()
        .gap(px(ROW_GAP))
        .max_h(px(list_max_height()))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .children(rows)
}

/// The hairline between the menu's parts, as the session menu's.
pub fn separator(palette: Palette) -> Div {
    div()
        .flex_none()
        .h(px(1.))
        .mx(px(4.))
        .my(px(3.))
        .bg(palette.menu_ring())
}

#[cfg(test)]
#[path = "section_pick_tests.rs"]
mod tests;
