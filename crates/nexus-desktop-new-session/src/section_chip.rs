//! The section chip, after the project's (board L1): the section the session goes in, or "No section", and its menu,
//! as the session menu's Move to section page lists it (`nexus_desktop_sidebar::section_pick`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_sidebar::rows::ROW_TEXT;
use nexus_desktop_sidebar::section_pick::{
    self, Choice, new_section_row, project_row, section_list, section_row, separator,
};
use nexus_desktop_ui::i18n::tr;
use nexus_desktop_ui::menu::MenuTrigger;
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;

use crate::chips::where_chip;
use crate::host::NewSessionHost;
use crate::menu_side::Side;
use crate::menus::{LaunchMenu, drop_for, menu_beside};

/// The chip for a session in `project`, with its menu while open, on `side` of it.
pub fn render_section_chip<H: NewSessionHost>(
    host: &H,
    project: SharedString,
    side: Side,
    frosted: bool,
    icon_only: bool,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let open = host.launch_menu() == Some(LaunchMenu::Section);
    let sections = host.sections();
    let pending = host.section_pending();
    let label = section_pick::chip_label(sections, pending);
    div()
        .relative()
        .min_w_0()
        .child(
            where_chip(
                "launch-section",
                Lucide::Rows3,
                label.into(),
                Some(open),
                frosted,
                icon_only,
                palette,
            )
            .debug_selector(|| "launch-section".into())
            .menu_trigger(
                open,
                cx,
                |this: &H| this.launch_menu() == Some(LaunchMenu::Section),
                |this: &mut H, window, cx| this.toggle_launch_menu(LaunchMenu::Section, window, cx),
            ),
        )
        .when(open, |frame| frame.child(host.menu_side().measure_chip()))
        .when_some(motion::presence("launch-section-menu", open, cx), |frame, phase| {
            let rows = section_pick::choices(sections, pending, &project);
            let menu = host
                .menu_side()
                .fit(side, render_section_pick_menu(host, rows, palette, cx));
            frame.child(menu_beside(
                side,
                phase.menu("launch-section-menu", drop_for(side), menu),
            ))
        })
        .into_any_element()
}

/// The section chip's menu: the project for no section, then the sections in a list that scrolls when long, then
/// New section.
fn render_section_pick_menu<H: NewSessionHost>(
    host: &H,
    rows: Vec<Choice>,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let pick =
        |id: Option<String>| cx.listener(move |this: &mut H, _: &ClickEvent, _, cx| this.pick_section(id.clone(), cx));
    let mut project = None;
    let mut sections = Vec::new();
    for choice in rows {
        match choice.id.clone() {
            None => {
                project = Some(
                    project_row(
                        "launch-section-project".into(),
                        choice.name.into(),
                        choice.picked,
                        palette,
                    )
                    .on_click(pick(None)),
                )
            }
            Some(id) => sections.push(
                section_row(
                    format!("launch-section-{id}"),
                    choice.name.into(),
                    choice.picked,
                    palette,
                )
                .on_click(pick(Some(id))),
            ),
        }
    }
    let has_sections = !sections.is_empty();
    host.launch_box("launch-section-menu", 240., palette, cx)
        .text_size(px(ROW_TEXT))
        .children(project)
        .when(has_sections, |menu| {
            menu.child(separator(palette)).child(section_list(
                "launch-section-list".into(),
                sections,
                host.section_scroll(),
            ))
        })
        .child(separator(palette))
        .child(
            new_section_row("launch-section-new".into(), tr("New section"), palette)
                .on_click(cx.listener(|this: &mut H, _, window, cx| this.new_section(window, cx))),
        )
        .into_any_element()
}

#[cfg(test)]
#[path = "section_chip_tests.rs"]
mod tests;
