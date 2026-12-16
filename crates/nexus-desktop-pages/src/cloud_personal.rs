//! Settings › Cloud's "Your instructions and skills" switch: this computer copies the person's own agent instructions
//! and skills (`~/.claude/CLAUDE.md`, `~/.claude/skills`, Codex's) to their cloud machines on every connect. It is
//! the Nexus app's `cloudPersonalFiles` setting, on by default; the cloud machines read it at each connect
//! (`nexus_cloud::desktop`'s `provision_for`). Off, the next connect removes the copy.

use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::desktop_app::{off_thread, save_settings};
use super::{DeviceCtx, palette, ui};

const TITLE: &str = "Your instructions and skills";
/// What the switch says.
const DETAIL: &str = "Copies your CLAUDE.md, AGENTS.md and skills folders to your cloud machines when they connect. \
                      Files with a key in them, and files over 256 KB, stay on this computer.";

pub(super) struct CloudPersonal {
    ctx: DeviceCtx,
    /// The saved switch; None until the settings are read.
    on: Option<bool>,
    saving: bool,
    error: Option<SharedString>,
}

impl CloudPersonal {
    pub(super) fn new(ctx: DeviceCtx, cx: &mut Context<Self>) -> Self {
        off_thread(
            cx,
            crate::desktop_settings::load,
            |this: &mut CloudPersonal, settings, _| {
                this.on = Some(settings.cloud_personal_files_on());
            },
        );
        CloudPersonal {
            ctx,
            on: None,
            saving: false,
            error: None,
        }
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        let Some(on) = self.on.map(|on| !on) else {
            return;
        };
        if self.saving || !crate::desktop_settings::writable() {
            return;
        }
        self.saving = true;
        self.error = None;
        save_settings(
            &self.ctx,
            cx,
            move |settings| {
                settings.cloud_personal_files = Some(on);
                Ok(())
            },
            |this, saved, _| {
                this.saving = false;
                match saved {
                    Ok((settings, ())) => this.on = Some(settings.cloud_personal_files_on()),
                    Err(error) => this.error = Some(error.into()),
                }
            },
        );
        cx.notify();
    }
}

impl Render for CloudPersonal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let locked = self.on.is_none() || self.saving || !crate::desktop_settings::writable();
        let switch = ui::switch("cloud-personal-files", self.on.unwrap_or(false), locked, palette);
        let control = if locked {
            switch.into_any_element()
        } else {
            switch
                .on_click(cx.listener(|this, _, _, cx| this.toggle(cx)))
                .into_any_element()
        };
        v_flex()
            .child(ui::setting_row(TITLE, DETAIL, control, palette))
            .children(
                self.error
                    .clone()
                    .map(|error| ui::error_line(error, palette).px(px(16.)).pb(px(10.))),
            )
    }
}
