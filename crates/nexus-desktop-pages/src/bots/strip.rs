//! The strip under the bot's message box: the session's strip (`composer.rs`'s `strip`), with the bot's model chip,
//! its usage gauge and the stash at the right, in the session's order and spacing (board C1).

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::Bot;

use super::BotPage;
use crate::palette::Palette;

impl BotPage {
    pub(super) fn render_strip(
        &mut self,
        bot: &Bot,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let right: Vec<AnyElement> = self
            .render_model_chip(bot, palette, window, cx)
            .into_iter()
            .chain(self.render_gauge(bot, palette, cx))
            .chain(self.render_stash(palette, cx))
            .collect();
        h_flex()
            .debug_selector(|| "bot-strip".into())
            .w_full()
            .min_h(px(28.))
            .pt(px(6.))
            .px(px(4.))
            .gap(px(2.))
            .child(div().flex_1().min_w_0())
            .child(
                h_flex()
                    .debug_selector(|| "bot-strip-right".into())
                    .min_w_0()
                    .flex_shrink(1.)
                    .gap(px(2.))
                    .children(right),
            )
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "strip_tests.rs"]
mod tests;
