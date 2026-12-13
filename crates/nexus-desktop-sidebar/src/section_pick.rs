//! The new session's section chip (board L1): which section a Code session goes in once it is made, or none, so it
//! stays in its project. A section's "+" opens New session with its section picked (`sidebar_sections.rs`); the chip
//! shows and changes that pick (`GroupsState::section_pending`). A session with no repository (No project, or a plain
//! project) has no chip: it goes where it always went.
//!
//! The chip's menu and the session menu's Move to section page list the same rows, drawn here: the project first,
//! with a folder and "No section" on its right, since picking it files the session in no section; then the sections,
//! in a list that scrolls once they pass `SHOWN_SECTIONS`; then New section. The project row and New section stay put
//! while the sections scroll between them.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::project_groups::Section;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::menu::menu_item_hover;
use nexus_desktop_ui::palette::Palette;

/// The chip's words with nothing picked: the session stays in its project.
pub const NO_SECTION: &str = "No section";

/// The sections the menu shows before its list scrolls: a long list keeps the project row and New section in reach.
pub const SHOWN_SECTIONS: usize = 7;

/// A row's height in these menus, as the session menu's rows.
const ROW_HEIGHT: f32 = 30.;

/// The gap between the list's rows, as `menu_box`'s.
const ROW_GAP: f32 = 1.;

/// Whether the where line shows the section chip: only for a session with a repository, picked here or in the cloud.
pub fn shows(plain: bool, has_repository: bool) -> bool {
    !plain && has_repository
}

/// The section picked for the next session, when it still exists: a section deleted meanwhile picks none.
pub fn picked<'a>(sections: &'a [Section], pending: Option<&str>) -> Option<&'a Section> {
    let pending = pending?;
    sections.iter().find(|section| section.id == pending)
}

/// The chip's words: the picked section's name, else "No section".
pub fn chip_label(sections: &[Section], pending: Option<&str>) -> String {
    picked(sections, pending).map_or_else(|| NO_SECTION.to_string(), |section| section.name.clone())
}

/// A row of the chip's menu: a section, or, with `id` None, the project itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: Option<String>,
    pub name: String,
    pub picked: bool,
}

/// The menu's rows, as the session menu's Move to section lists them: the project, `project`, checked while no section
/// is picked, then each section in the sidebar's order.
pub fn choices(sections: &[Section], pending: Option<&str>, project: &str) -> Vec<Choice> {
    let current = picked(sections, pending).map(|section| section.id.as_str());
    std::iter::once(Choice {
        id: None,
        name: project.to_string(),
        picked: current.is_none(),
    })
    .chain(sections.iter().map(|section| Choice {
        id: Some(section.id.clone()),
        name: section.name.clone(),
        picked: current == Some(section.id.as_str()),
    }))
    .collect()
}

/// How far down the sections' list starts when the menu opens: far enough that the checked section shows as its last
/// row, else at the top. Every row is `ROW_HEIGHT` tall, so this is known before the list is drawn; gpui's
/// `scroll_to_item` is not, as it does nothing on a list's first frame and the two menus share the handle at different
/// places on screen.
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
