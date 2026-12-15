//! The Sessions tab (boards S1 and S2): every session that holds something on this computer.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Window, div, px};
use nexus_desktop_ui::palette::Palette;

use crate::page::ResourcesPage;
use crate::widgets::empty_state;

/// The footer under the list.
pub const FOOTER: &str =
    "A loaded session stops by itself after 30 idle minutes, or 6 hours while it keeps a background command.";

impl ResourcesPage {
    pub(crate) fn render_sessions(&mut self, palette: Palette, _: &mut Window, _: &mut Context<Self>) -> AnyElement {
        if self.session_count() == 0 {
            return empty_state(
                Lucide::Cpu,
                "No sessions hold anything here",
                "A session shows here while its agent runs or it keeps a worktree on this computer.",
                palette,
            )
            .into_any_element();
        }
        v_flex()
            .gap(px(16.))
            .child(
                div()
                    .debug_selector(|| "resources-sessions-footer".into())
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(FOOTER),
            )
            .into_any_element()
    }
}
