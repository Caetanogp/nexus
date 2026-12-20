//! A bot on the person's plan: its runs wait in Gateway's queue until this app asks for them (`nexus_cloud`'s
//! `claim_bot_runs`). The app asks every 30 seconds by itself. While the chat shows a run that waits, it asks sooner.

use nexus_task::SpawnBoxed;
use std::time::{Duration, Instant};

use gpui_kit::*;
use nexus_client::bot_sessions::RunCard;
use nexus_client::bots::{Bot, BotOwnerKind, BotPays, BotRunStatus, BotRunsOn};

use super::BotPage;

/// How long after one ask the chat may ask again.
const AGAIN: Duration = Duration::from_secs(5);

/// When the chat asked last.
#[derive(Default)]
pub(super) struct Asks(Option<Instant>);

impl Asks {
    /// Whether to ask at `now`; a yes counts as an ask.
    fn due(&mut self, now: Instant) -> bool {
        let due = self.0.is_none_or(|last| now.duration_since(last) >= AGAIN);
        if due {
            self.0 = Some(now);
        }
        due
    }
}

/// Whether a run of `bot` waits for this app to start it: one is queued, none is at work, and the person's plan pays.
fn waits(bot: &Bot, cards: &[RunCard]) -> bool {
    let has = |status| cards.iter().any(|card| card.run.status == status);
    bot.owner_kind == BotOwnerKind::Person
        && bot.pays == Some(BotPays::Plan)
        && bot.runs_on != BotRunsOn::Unknown
        && !bot.paused
        && has(BotRunStatus::Queued)
        && !has(BotRunStatus::Running)
}

impl BotPage {
    /// Ask Gateway for the runs that wait for the person's plan, when the chat shows one.
    pub(super) fn ask_for_plan_runs(&mut self, cx: &App) {
        let bots = self.bots.read(cx);
        let waiting = bots
            .bot(&self.id)
            .zip(bots.chat(&self.id).ready())
            .is_some_and(|(bot, chat)| waits(bot, &chat.cards));
        if !waiting || !self.plan_asks.due(Instant::now()) {
            return;
        }
        let Some(cloud) = nexus_desktop_sessions::cloud::get() else {
            return;
        };
        nexus_desktop_sessions::code_run::runtime().spawn_boxed(async move {
            if let Err(error) = cloud.claim_bot_runs().await {
                eprintln!("nexus-desktop: bot runs on the plan: {error}");
            }
        });
    }
}

#[cfg(test)]
#[path = "plan_claim_tests.rs"]
mod tests;
