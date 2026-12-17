//! The where line under the composer: the project, its section, where the session runs and the workspace, as quiet
//! chips. Each chip opens its menu beside it; the window draws the menu's body ([`NewSessionHost::launch_menu_body`]).
//! The window works out what the line shows ([`WhereLook`]), and how a crowded strip sheds names (`where_fit.rs`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_sessions::code::THIS_COMPUTER;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::menu::MenuTrigger;
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;

use crate::chips::{context_chip, hinted_chip};
use crate::focus_hint::FocusHint;
use crate::host::NewSessionHost;
use crate::menus::{LaunchMenu, drop_for, menu_beside};
use crate::place::RunPlace;
use crate::section_chip::render_section_chip;

/// What the where line shows, as the window works it out.
pub struct WhereLook {
    /// No project: the line reads "No project", "No branch" and the machine.
    pub plain: bool,
    /// The project chip's words.
    pub project: SharedString,
    /// The project chip keeps to 120 px.
    pub short_project: bool,
    /// The section chip, as its icon alone when `Some(true)`; none when the session has no section to pick.
    pub section: Option<bool>,
    /// Where it runs, for the machine chip; none when the account has no machines.
    pub machine: Option<RunPlace>,
    /// The machine chip's words while the session follows its project's default ("nexus's default"), over the
    /// place's name.
    pub default_label: Option<SharedString>,
    /// Machine chips show their icon alone.
    pub machine_icon_only: bool,
    /// Why this computer can't take the session now, shown as a quiet "this computer" label.
    pub control_reason: Option<&'static str>,
    /// The workspace chip's icon and words, for a git project off the cloud.
    pub workspace: Option<(Lucide, SharedString)>,
    /// The strip's measuring layer (`where_fit.rs`), when the line is in it.
    pub measure: Option<AnyElement>,
    /// The screen's art shows through.
    pub frosted: bool,
}

/// [`chip_with_menu`] for a chip outside this line, such as the cloud's account chip.
pub fn menu_chip<H: NewSessionHost>(
    host: &H,
    chip: Stateful<Div>,
    menu: LaunchMenu,
    key: &'static str,
    plain: bool,
    palette: Palette,
    cx: &mut Context<H>,
) -> Div {
    chip_with_menu(host, chip, None, menu, key, plain, palette, cx)
}

/// A chip and, while `menu` is open or leaving, its menu beside it. `focus` is the id and hint of a chip the keyboard
/// reaches: Enter and Space open its menu.
#[allow(clippy::too_many_arguments)]
fn chip_with_menu<H: NewSessionHost>(
    host: &H,
    chip: Stateful<Div>,
    focus: Option<(&'static str, SharedString)>,
    menu: LaunchMenu,
    key: &'static str,
    plain: bool,
    palette: Palette,
    cx: &mut Context<H>,
) -> Div {
    let open = host.launch_menu() == Some(menu);
    let side = host.menu_side().side();
    let chip = chip.menu_trigger(
        open,
        cx,
        move |this: &H| this.launch_menu() == Some(menu),
        move |this: &mut H, window, cx| this.toggle_launch_menu(menu, window, cx),
    );
    let chip = match focus {
        None => chip.into_any_element(),
        Some((id, hint)) => {
            let chip = chip.on_key_down(cx.listener(move |this: &mut H, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if !key.modifiers.modified() && matches!(key.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.toggle_launch_menu(menu, window, cx);
                }
            }));
            FocusHint {
                id,
                chip,
                hint,
                open,
                palette,
            }
            .into_any_element()
        }
    };
    // The frame shrinks with its chip, so a long name truncates and never runs under the right half.
    div()
        .relative()
        .min_w_0()
        .child(chip)
        .when(open, |frame| frame.child(host.menu_side().measure_chip()))
        .when_some(motion::presence(key, open, cx), |frame, phase| {
            let body = host.launch_menu_body(menu, plain, palette, cx);
            let body = host.menu_side().fit(side, body);
            frame.child(menu_beside(side, phase.menu(key, drop_for(side), body)))
        })
}

/// The where line, under the classic composer's box or in the minimal composer's strip.
pub fn render_where_line<H: NewSessionHost>(host: &H, look: WhereLook, palette: Palette, cx: &mut Context<H>) -> Div {
    let open = host.launch_menu();
    host.menu_side().track(open);
    let side = host.menu_side().side();
    let frosted = look.frosted;
    let plain = look.plain;

    let project_chip = context_chip(
        "launch-project",
        Lucide::Folder,
        look.project.clone(),
        Some(open == Some(LaunchMenu::Project)),
        frosted,
        palette,
    )
    .when(look.short_project, |chip| chip.max_w(px(120.)));
    let project_chip = chip_with_menu(
        host,
        project_chip,
        None,
        LaunchMenu::Project,
        "launch-project-menu",
        plain,
        palette,
        cx,
    );
    let section_chip = look
        .section
        .map(|icon_only| render_section_chip(host, look.project.clone(), side, frosted, icon_only, palette, cx));
    // No project: nothing is cloned, so there is no branch to pick.
    let branch_chip = plain.then(|| {
        context_chip(
            "launch-branch",
            Lucide::GitBranch,
            "No branch".into(),
            None,
            frosted,
            palette,
        )
    });
    let default_label = look.default_label;
    let machine_chip = look.machine.map(|place| {
        let hint = place.full_name();
        let chip = hinted_chip(
            "launch-machine",
            place.icon(),
            default_label.unwrap_or_else(|| place.name()),
            hint.clone(),
            Some(open == Some(LaunchMenu::Machine)),
            frosted,
            look.machine_icon_only,
            palette,
        );
        chip_with_menu(
            host,
            chip,
            Some(("launch-machine", hint)),
            LaunchMenu::Machine,
            "launch-machine-menu",
            plain,
            palette,
            cx,
        )
    });
    let workspace_chip = look.workspace.map(|(icon, label)| {
        let chip = context_chip(
            "launch-workspace",
            icon,
            label,
            Some(open == Some(LaunchMenu::Workspace)),
            frosted,
            palette,
        );
        chip_with_menu(
            host,
            chip,
            None,
            LaunchMenu::Workspace,
            "launch-workspace-menu",
            plain,
            palette,
            cx,
        )
    });
    let icon_only = look.machine_icon_only;
    // The strip's left half (`composer_strip.rs`): it shrinks before the launch chips on its right do, and its chips
    // truncate rather than wrap.
    h_flex()
        .relative()
        .min_w_0()
        .gap(px(2.))
        .children(look.measure)
        // What and where sit together; the workspace follows.
        .child(project_chip)
        .children(section_chip)
        .children(branch_chip)
        .children(machine_chip)
        .when_some(look.control_reason, |row, reason| {
            row.child(
                h_flex()
                    .id("launch-local-machine")
                    .debug_selector(|| "launch-local-machine".into())
                    .flex_none()
                    .h(px(28.))
                    .map(|label| {
                        if icon_only {
                            label.w(px(28.)).justify_center()
                        } else {
                            label.px(px(8.))
                        }
                    })
                    .gap(px(6.))
                    .text_size(px(13.))
                    .text_color(palette.faint)
                    .aria_label(reason)
                    .tooltip(move |window, cx| Tooltip::new(reason).build(window, cx))
                    .child(glyph(Lucide::Laptop, palette.faint).size(px(14.)))
                    .when(!icon_only, |label| label.child(THIS_COMPUTER)),
            )
        })
        .children(workspace_chip)
}

#[cfg(test)]
#[path = "where_line_tests.rs"]
mod tests;
