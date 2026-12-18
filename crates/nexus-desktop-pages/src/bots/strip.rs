//! The strip under the bot's message box: the session's strip (`composer.rs`'s `strip`), with the bot's model chip,
//! its usage gauge and the stash at the right, in the session's order and spacing (board C1).

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bot_sessions::RunCard;
use nexus_client::bots::{Bot, BotRunStatus};
use nexus_desktop_ui::composer_parts::{activity_dot, activity_pill};
use nexus_desktop_ui::i18n::tr;

use super::BotPage;
use super::run_blocks::ms;
use super::transcript::ago;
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
            .chain(self.render_gauge(bot, super::pay_strip::GaugeAt::Strip, palette, cx))
            .chain(self.render_stash(palette, cx))
            .collect();
        h_flex()
            .debug_selector(|| "bot-strip".into())
            .w_full()
            .min_h(px(28.))
            .pt(px(6.))
            .px(px(4.))
            .gap(px(2.))
            .children(self.render_waiting(palette, cx))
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

    /// The session's activity pill at the strip's left end while a run waits for the person's decision (board C5):
    /// its still dot in the waiting tone, "Waiting for you", and how long it has waited.
    fn render_waiting(&self, palette: Palette, cx: &App) -> Option<AnyElement> {
        let cards = &self.bots.read(cx).chat(&self.id).ready()?.cards;
        let since = waiting_since(cards)?;
        let pill = activity_pill(
            "bot-activity",
            activity_dot(palette.waiting(), true),
            tr("Waiting for you"),
            Some(ago(since)),
            false,
            palette,
        );
        Some(pill.debug_selector(|| "bot-activity".into()).into_any_element())
    }
}

/// Since when (ms since 1970) the chat's newest run that needs the person's decision has waited. None when no run
/// waits. Cards come newest first.
pub(super) fn waiting_since(cards: &[RunCard]) -> Option<i64> {
    let run = &cards
        .iter()
        .find(|card| card.run.status == BotRunStatus::NeedsDecision)?
        .run;
    let at = run.ended_at.as_deref().or(run.started_at.as_deref());
    Some(ms(at.unwrap_or(&run.queued_at)))
}

#[cfg(test)]
#[path = "strip_tests.rs"]
mod tests;
