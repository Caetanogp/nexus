//! The Disk tab (boards D1 to D3): what Nexus keeps on this disk, what is safe to free, and each worktree.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Window, div, px};
use nexus_desktop_ui::palette::Palette;

use crate::page::ResourcesPage;
use crate::widgets::empty_state;

impl ResourcesPage {
    pub(crate) fn render_disk(&mut self, palette: Palette, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let disk = self.disk.read(cx);
        if !disk.listed() {
            return v_flex()
                .debug_selector(|| "resources-disk-reading".into())
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(palette.faint)
                        .child("Reading worktrees…"),
                )
                .into_any_element();
        }
        if disk.rows().is_empty() {
            return empty_state(
                Lucide::HardDrive,
                "No worktrees on this computer",
                "Sessions that work in a worktree keep it here until it is removed.",
                palette,
            )
            .into_any_element();
        }
        v_flex().into_any_element()
    }
}
