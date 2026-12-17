//! "Runs on", the machine chip's menu: this computer, Cloud (a machine of its own, made when the session starts), the
//! project's own default, then the person's servers with their status, the other sessions' running machines, and Add a
//! server. The window reads what it shows into a [`MachineMenu`]; a click asks the window to
//! [`NewSessionHost::pick_machine`]. The checked row is the [`RunPlace`] the chip names.

use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::i18n::tr;
use nexus_desktop_ui::menu::{UNAVAILABLE, menu_item_hover, menu_label, menu_row, menu_row_marked, menu_row_still};
use nexus_desktop_ui::palette::Palette;

use crate::chips::{CLOUD_HINT, cloud_closed_note};
use crate::host::NewSessionHost;
use crate::place::RunPlace;

/// What a row of "Runs on" picks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachinePick {
    /// This computer.
    Here,
    /// A machine of its own in the cloud.
    Cloud,
    /// The server with this id.
    Server(String),
    /// The cloud machine of another session, by its id: the new session gets a worktree of its own there.
    Running(String),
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

/// A row of "Running machines": the cloud machine of another session, named by that session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningRow {
    pub machine: String,
    pub session: String,
}

/// What "Runs on" shows, as the window reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineMenu {
    /// Where the session runs: its row is checked.
    pub place: RunPlace,
    /// The session follows its project's default, whose row is checked instead of Cloud.
    pub following: bool,
    pub servers: Vec<ServerRow>,
    /// The other sessions' machines that run now and have a checkout to branch from.
    pub running: Vec<RunningRow>,
    /// Why cloud machines are unavailable (`chips::cloud_closed`): Cloud is greyed and inert with this line.
    pub cloud_closed: Option<&'static str>,
}

impl MachineMenu {
    /// Cloud is checked, unless the project's default row stands for it.
    pub fn cloud_picked(&self) -> bool {
        self.place == RunPlace::Cloud && !self.following
    }

    /// Server `id` is checked.
    pub fn server_picked(&self, id: &str) -> bool {
        matches!(&self.place, RunPlace::Server { id: picked, .. } if picked == id)
    }

    /// The running machine `id` is checked.
    pub fn running_picked(&self, id: &str) -> bool {
        matches!(&self.place, RunPlace::Running { machine, .. } if machine == id)
    }
}

/// The hint of another session's machine.
const RUNNING_HINT: &str = "Shares its machine, in a worktree of its own";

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
    // The keyboard reaches every row: Tab moves, Enter picks. A press leaves the focus where it is.
    let reached = move |row: Stateful<Div>| {
        row.tab_index(0)
            .focus_visible(|style| menu_item_hover(style, palette))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    };
    let row = |id: String, place: RunPlace, hint: SharedString, picked: bool| {
        reached(menu_row_marked(
            SharedString::from(id.clone()),
            place.name(),
            Some(hint),
            picked,
            Some(glyph(place.icon(), palette.icon).size(px(14.)).into_any_element()),
            palette,
        ))
        .debug_selector(move || id.clone())
    };
    let servers: Vec<_> = menu
        .servers
        .iter()
        .map(|server| {
            let place = RunPlace::Server {
                id: server.id.clone(),
                name: server.name.clone(),
            };
            row(
                format!("launch-machine-{}", server.id),
                place,
                server.hint.clone().into(),
                menu.server_picked(&server.id),
            )
            .on_click(pick(MachinePick::Server(server.id.clone())))
        })
        .collect();
    let running: Vec<_> = menu
        .running
        .iter()
        .map(|running| {
            let place = RunPlace::Running {
                machine: running.machine.clone(),
                session: running.session.clone(),
            };
            row(
                format!("launch-running-{}", running.machine),
                place,
                tr(RUNNING_HINT),
                menu.running_picked(&running.machine),
            )
            .on_click(pick(MachinePick::Running(running.machine.clone())))
        })
        .collect();
    frame
        .child(menu_label("Runs on", palette))
        .child(
            row(
                "launch-machine-here".into(),
                RunPlace::ThisComputer,
                here_hint().into(),
                menu.place == RunPlace::ThisComputer,
            )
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
            None => row(
                "launch-machine-cloud".into(),
                RunPlace::Cloud,
                CLOUD_HINT.into(),
                menu.cloud_picked(),
            )
            .on_click(pick(MachinePick::Cloud))
            .into_any_element(),
        })
        // A project's own choice: greyed while projects are off. Cloud above still runs a repository in the cloud in
        // both modes.
        .children(default_row)
        .children(servers)
        .when(!running.is_empty(), |menu| {
            menu.child(div().h(px(8.)))
                .child(menu_label("Running machines", palette))
                .children(running)
        })
        .child(div().h(px(8.)))
        .child(
            reached(menu_row(
                "launch-add-server",
                "Add a server…".into(),
                None,
                false,
                palette,
            ))
            .debug_selector(|| "launch-add-server".into())
            .on_click(pick(MachinePick::AddServer)),
        )
        .into_any_element()
}

#[cfg(test)]
#[path = "machine_menu_tests.rs"]
mod tests;
