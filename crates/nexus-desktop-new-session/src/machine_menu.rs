//! "Runs on", the machine chip's menu: this computer, Cloud (a machine of its own, made when the session starts), the
//! project's own default, then the person's servers with their status, and Add a server. The window reads what it
//! shows into a [`MachineMenu`]; a click asks the window to [`NewSessionHost::pick_machine`].

use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_sessions::code::THIS_COMPUTER;
use nexus_desktop_ui::menu::{UNAVAILABLE, menu_label, menu_row, menu_row_still};
use nexus_desktop_ui::palette::Palette;

use crate::chips::{CLOUD_HINT, cloud_closed_note};
use crate::host::NewSessionHost;

/// What a row of "Runs on" picks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachinePick {
    /// This computer.
    Here,
    /// A machine of its own in the cloud.
    Cloud,
    /// The server with this id.
    Server(String),
    /// Add a server: Settings › Servers.
    AddServer,
}

/// A server's row: its name, and its status and address as the hint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerRow {
    pub id: String,
    pub name: String,
    pub hint: String,
}

/// What "Runs on" shows, as the window reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineMenu {
    /// The session has no project.
    pub plain: bool,
    /// The session runs in the cloud.
    pub cloud: bool,
    /// The session follows its project's default, whose row is checked instead of Cloud.
    pub following: bool,
    /// The server the project runs on, or the one its missing copy was picked on.
    pub picked_server: Option<String>,
    pub servers: Vec<ServerRow>,
    /// Why cloud machines are unavailable (`chips::cloud_closed`): Cloud is greyed and inert with this line.
    pub cloud_closed: Option<&'static str>,
}

impl MachineMenu {
    /// This computer is checked: not the cloud, and no server picked (always, with no project).
    pub fn here_picked(&self) -> bool {
        !self.cloud && (self.plain || self.picked_server.is_none())
    }

    /// Cloud is checked, unless the project's default row stands for it.
    pub fn cloud_picked(&self) -> bool {
        self.cloud && !self.following
    }

    /// Server `id` is checked: a project session on that server.
    pub fn server_picked(&self, id: &str) -> bool {
        !self.cloud && !self.plain && self.picked_server.as_deref() == Some(id)
    }
}

/// This computer's hint: when a session there stops.
pub fn here_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "Stops when this Mac sleeps or Nexus quits"
    } else {
        "Stops when this computer sleeps or Nexus quits"
    }
}

/// The menu, in the host's launch box. `default_row` is the project's own choice (`projects_mode.rs` in the app),
/// drawn after Cloud.
pub fn render_machine_menu<H: NewSessionHost>(
    host: &H,
    menu: &MachineMenu,
    default_row: Option<AnyElement>,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let frame = host.launch_box("launch-machine-menu", 256., palette, cx);
    let pick = |pick: MachinePick| {
        cx.listener(move |this: &mut H, _: &ClickEvent, window, cx| this.pick_machine(pick.clone(), window, cx))
    };
    let servers: Vec<_> = menu
        .servers
        .iter()
        .map(|server| {
            let id = format!("launch-machine-{}", server.id);
            menu_row(
                SharedString::from(id.clone()),
                server.name.clone().into(),
                Some(server.hint.clone().into()),
                menu.server_picked(&server.id),
                palette,
            )
            .debug_selector(move || id.clone())
            .on_click(pick(MachinePick::Server(server.id.clone())))
        })
        .collect();
    frame
        .child(menu_label("Runs on", palette))
        .child(
            menu_row(
                "launch-machine-here",
                THIS_COMPUTER.into(),
                Some(here_hint().into()),
                menu.here_picked(),
                palette,
            )
            .debug_selector(|| "launch-machine-here".into())
            .on_click(pick(MachinePick::Here)),
        )
        .child(match menu.cloud_closed {
            // Cloud machines are unavailable: the row stays, greyed and inert, with why. No pick, no repository menu.
            Some(reason) => v_flex()
                .child(
                    menu_row_still(
                        "launch-machine-cloud-off",
                        "Cloud".into(),
                        Some(CLOUD_HINT.into()),
                        false,
                        palette,
                    )
                    .debug_selector(|| "launch-machine-cloud-off".into())
                    .opacity(UNAVAILABLE)
                    .cursor_default()
                    .on_click(|_, _, cx| cx.stop_propagation()),
                )
                .child(cloud_closed_note(reason, palette))
                .into_any_element(),
            None => menu_row(
                "launch-machine-cloud",
                "Cloud".into(),
                Some(CLOUD_HINT.into()),
                menu.cloud_picked(),
                palette,
            )
            .debug_selector(|| "launch-machine-cloud".into())
            .on_click(pick(MachinePick::Cloud))
            .into_any_element(),
        })
        // A project's own choice: greyed while projects are off. Cloud above still runs a repository in the cloud in
        // both modes.
        .children(default_row)
        .children(servers)
        .child(div().h(px(8.)))
        .child(
            menu_row("launch-add-server", "Add a server…".into(), None, false, palette)
                .debug_selector(|| "launch-add-server".into())
                .on_click(pick(MachinePick::AddServer)),
        )
        .into_any_element()
}

#[cfg(test)]
#[path = "machine_menu_tests.rs"]
mod tests;
