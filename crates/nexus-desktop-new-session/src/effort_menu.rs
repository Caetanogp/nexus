//! The effort chip's menu: "Default", then each level the agent's model takes. A pick is kept with its model, as the
//! model panel keeps it, and closes the menu.

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::menu::{menu_label, menu_row};
use nexus_desktop_ui::palette::Palette;
use nexus_workbench::event::Effort;

use crate::chips::effort_name;
use crate::host::NewSessionHost;

/// The menu over `efforts`, the levels the model takes, with the form's effort checked.
pub fn render_effort_menu<H: NewSessionHost>(
    host: &H,
    efforts: &[(Effort, &'static str)],
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let current = host.form().effort;
    host.launch_box("launch-effort-menu", 240., palette, cx)
        .child(menu_label("Effort", palette))
        .child(
            menu_row(
                "launch-effort-default",
                "Default".into(),
                None,
                current.is_none(),
                palette,
            )
            .on_click(cx.listener(|this: &mut H, _, _, cx| pick_effort(this, None, cx))),
        )
        .children(efforts.iter().map(|&(effort, _)| {
            menu_row(
                SharedString::from(format!("launch-effort-{}", effort.as_str())),
                effort_name(effort).into(),
                None,
                current == Some(effort),
                palette,
            )
            .on_click(cx.listener(move |this: &mut H, _, _, cx| pick_effort(this, Some(effort), cx)))
        }))
        .into_any_element()
}

/// An effort picked for the new session, kept with its model as the panel keeps it.
pub fn pick_effort<H: NewSessionHost>(host: &mut H, effort: Option<Effort>, cx: &mut Context<H>) {
    host.form_mut().effort = effort;
    host.form_mut().remember_model();
    host.close_launch_menu(cx);
}

#[cfg(test)]
#[path = "effort_menu_tests.rs"]
mod tests;
