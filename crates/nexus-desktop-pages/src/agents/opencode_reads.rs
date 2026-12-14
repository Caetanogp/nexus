//! The OpenCode read-only MCP opt-in for new sessions.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::desktop_app::{off_thread, save_settings};
use super::super::{DeviceCtx, palette, ui};
use super::read_permissions::tool_list;

const DETAIL: &str = "Allow OpenCode to run read-only Nexus MCP tools without asking. This computer and its linked servers only. Applies when you send a message between turns.";

pub(super) struct OpencodeReads {
    ctx: DeviceCtx,
    on: Option<bool>,
    saving: bool,
    preview_open: bool,
    error: Option<SharedString>,
    actions: Vec<String>,
}

impl OpencodeReads {
    pub(super) fn new(ctx: DeviceCtx, cx: &mut Context<Self>) -> Self {
        off_thread(cx, crate::desktop_settings::load, |this: &mut Self, settings, _| {
            this.on = Some(settings.opencode_allows_mcp_reads());
        });
        Self {
            ctx,
            on: None,
            saving: false,
            preview_open: false,
            error: None,
            actions: nexus_workbench::harness::opencode_read_actions().collect(),
        }
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        let Some(next) = toggled(self.on, self.saving, crate::desktop_settings::writable()) else {
            return;
        };
        self.saving = true;
        self.error = None;
        save_settings(
            &self.ctx,
            cx,
            move |settings| {
                settings.opencode_allow_mcp_reads = Some(next);
                Ok(())
            },
            |this, result, _| {
                this.saving = false;
                match result {
                    Ok((settings, ())) => this.on = Some(settings.opencode_allows_mcp_reads()),
                    Err(error) => this.error = Some(error.into()),
                }
            },
        );
        cx.notify();
    }
}

fn toggled(on: Option<bool>, saving: bool, writable: bool) -> Option<bool> {
    if saving || !writable {
        return None;
    }
    on.map(|on| !on)
}

impl Render for OpencodeReads {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let locked = toggled(self.on, self.saving, crate::desktop_settings::writable()).is_none();
        let switch = ui::switch("agents-opencode-reads", self.on.unwrap_or(false), locked, palette)
            .when(!locked, |switch| {
                switch.on_click(cx.listener(|this, _, _, cx| this.toggle(cx)))
            });
        let control = h_flex()
            .gap(px(8.))
            .items_center()
            .child(
                ui::ghost_button(
                    "agents-opencode-reads-preview",
                    if self.preview_open { "Hide tools" } else { "View tools" },
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.preview_open = !this.preview_open;
                    cx.notify();
                })),
            )
            .child(switch);
        v_flex()
            .w_full()
            .min_w(px(0.))
            .child(ui::setting_row("Read-only Nexus tools", DETAIL, control, palette))
            .when(self.preview_open, |column| {
                column.child(div().px(px(16.)).pb(px(12.)).child(ui::card(palette).child(tool_list(
                    "agents-opencode-reads-list",
                    &self.actions,
                    palette,
                ))))
            })
            .children(
                self.error
                    .clone()
                    .map(|error| ui::error_line(error, palette).px(px(16.)).pb(px(10.))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_switch_can_change_only_after_loading_and_when_writable() {
        assert_eq!(toggled(None, false, true), None);
        assert_eq!(toggled(Some(false), false, true), Some(true));
        assert_eq!(toggled(Some(true), false, true), Some(false));
        assert_eq!(toggled(Some(true), true, true), None);
        assert_eq!(toggled(Some(true), false, false), None);
    }
}
