//! Renaming a server in Settings › Servers: "Rename" in a row's "…" menu turns its name into a field. Enter or
//! leaving the field saves the new name; Esc keeps the old one. The name is only how Nexus shows the server (the
//! sidebar, the session picker): its connection, host and sessions stay as they are (`machines.rs`'s `sync` keeps a
//! server whose address did not change).

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::settings::{MachineSetting, Settings};

use super::super::ui;
use super::ServersPage;
use crate::palette::Palette;

/// A rename on its way: the server and its field.
pub(super) struct Renaming {
    pub id: String,
    pub field: Entity<InputState>,
    _events: Subscription,
}

/// Names server `id` `name`. A cloud machine is renamed on the Cloud page.
pub(super) fn rename_server(settings: &mut Settings, id: &str, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("A server needs a name.".into());
    }
    let server = settings
        .machines
        .iter_mut()
        .find(|machine| machine.id == id && machine.kind == "ssh")
        .ok_or_else(|| "That server is not on the list.".to_string())?;
    server.name = name.to_string();
    Ok(())
}

impl ServersPage {
    /// Turns server `id`'s name into a field holding it, focused.
    pub(super) fn start_rename(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.server_name(&id) else { return };
        let field = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let events = cx.subscribe_in(
            &field,
            window,
            |this: &mut ServersPage, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.finish_rename(cx),
                _ => {}
            },
        );
        field.update(cx, |state, cx| state.focus(window, cx));
        self.renaming = Some(Renaming {
            id,
            field,
            _events: events,
        });
        cx.notify();
    }

    /// Saves the field's name, unless it is empty or unchanged.
    pub(super) fn finish_rename(&mut self, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else { return };
        let name = renaming.field.read(cx).value().trim().to_string();
        if name.is_empty() || self.server_name(&renaming.id).as_deref() == Some(name.as_str()) {
            cx.notify();
            return;
        }
        let id = renaming.id;
        self.save(move |settings| rename_server(settings, &id, &name).map(|()| None), cx);
    }

    /// Esc: the old name stays.
    pub(super) fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if self.renaming.take().is_some() {
            cx.notify();
        }
    }

    fn server_name(&self, id: &str) -> Option<String> {
        match &self.servers {
            super::Load::Ready(servers) => servers
                .iter()
                .find(|server| server.id == id)
                .map(|server| server.name.clone()),
            _ => None,
        }
    }

    /// The row's name: its text, or its field while it is renamed.
    pub(super) fn render_name(&self, server: &MachineSetting, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        match self.renaming.as_ref().filter(|renaming| renaming.id == server.id) {
            Some(renaming) => div()
                .w(px(220.))
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        this.cancel_rename(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(ui::input_box(&renaming.field, palette).h(px(24.)))
                .into_any_element(),
            None => div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.strong)
                .child(server.name.clone())
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn settings() -> Settings {
        Settings {
            machines: vec![
                MachineSetting {
                    id: "box".into(),
                    name: "box".into(),
                    kind: "ssh".into(),
                    ssh: "me@box".into(),
                    cloud: None,
                },
                MachineSetting {
                    id: "cloud-1".into(),
                    name: "Cloud".into(),
                    kind: "cloud".into(),
                    ssh: String::new(),
                    cloud: None,
                },
            ],
            ..Settings::default()
        }
    }

    #[test]
    fn renames_an_ssh_server_and_keeps_its_address() {
        let mut settings = settings();
        rename_server(&mut settings, "box", "  Build box ").expect("renamed");
        assert_eq!(settings.machines[0].name, "Build box");
        assert_eq!(settings.machines[0].ssh, "me@box");
    }

    #[test]
    fn refuses_an_empty_name_a_cloud_machine_and_a_server_not_listed() {
        let mut settings = settings();
        assert!(rename_server(&mut settings, "box", "   ").is_err());
        assert!(
            rename_server(&mut settings, "cloud-1", "Mine").is_err(),
            "cloud machines rename on Cloud"
        );
        assert!(rename_server(&mut settings, "gone", "x").is_err());
        assert_eq!(settings.machines[0].name, "box");
        assert_eq!(settings.machines[1].name, "Cloud");
    }
}
