//! What a bot's run says of itself in the chat: a word for its state, and the line under it. A run that waits says why
//! and what the person can do, so a card never promises a start that is not coming. No state and no Gateway: the views
//! call [`said`].

use nexus_client::bot_sessions::RunCard;
use nexus_client::bots::{Bot, BotPauseReason, BotRun, BotRunStatus};
use nexus_desktop_services::model::epoch_ms;

/// The longest a start normally takes: Gateway looks for queued runs every 30 seconds.
pub const SLOW_START_MS: i64 = 2 * 60_000;

/// The longest a run waits and still starts. Gateway ends an older one as failed, because its message is out of date.
pub const MAX_WAIT_MS: i64 = 6 * 60 * 60_000;

/// What a run says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub word: &'static str,
    /// The bot's outcome line, or what the state means. None when the word says all there is.
    pub line: Option<String>,
}

/// What `card`'s run of `bot` says at `now_ms`. `cards` are the chat's cards, this one too.
pub fn said(bot: &Bot, card: &RunCard, cards: &[RunCard], now_ms: i64) -> Said {
    let run = &card.run;
    let (word, line) = match run.status {
        BotRunStatus::Queued => queued(bot, run, cards, now_ms),
        BotRunStatus::Running => ("Working…", Some("It is working on it.".into())),
        BotRunStatus::Done => ("Done", None),
        BotRunStatus::Failed if started_too_late(run) => (
            "Not started",
            Some(again(card, "It waited more than 6 hours, so it did not run.")),
        ),
        BotRunStatus::Failed => ("Failed", Some(again(card, "It stopped before it could answer."))),
        BotRunStatus::NeedsDecision => ("Needs your decision", None),
        BotRunStatus::Cancelled => ("Cancelled", None),
        BotRunStatus::Expired => ("Expired", Some(again(card, "It stopped before it could answer."))),
        BotRunStatus::Unknown => ("Unknown state", None),
    };
    Said {
        word,
        line: run.outcome_line.clone().or(line),
    }
}

/// Whether nothing has started `run` for longer than a start takes.
pub fn overdue(run: &BotRun, now_ms: i64) -> bool {
    run.status == BotRunStatus::Queued && waited_ms(run, now_ms) >= SLOW_START_MS
}

/// Whether a pause holds `bot`'s queued runs. A quota pause stops new triggers only.
fn held(bot: &Bot) -> bool {
    bot.paused && bot.paused_reason != Some(BotPauseReason::Quota)
}

fn queued(bot: &Bot, run: &BotRun, cards: &[RunCard], now_ms: i64) -> (&'static str, Option<String>) {
    if held(bot) {
        let line = if bot.paused_reason.is_some_and(BotPauseReason::by_hand) {
            "The bot is paused. Resume it to start this."
        } else {
            "The bot is paused. This waits until the pause ends."
        };
        return ("On hold", Some(line.into()));
    }
    // A bot runs one thing at a time.
    if cards.iter().any(|other| other.run.status == BotRunStatus::Running) {
        return ("Waiting", Some("It starts when the current run ends.".into()));
    }
    if overdue(run, now_ms) {
        let waited = waited(waited_ms(run, now_ms));
        return (
            "Not started",
            Some(format!(
                "Nothing has started it for {waited}. It is still in line, so you don't need to send it again."
            )),
        );
    }
    ("Queued", Some("It starts soon.".into()))
}

/// `line`, and for a message what the person can do. A trigger's run has no message to send again.
fn again(card: &RunCard, line: &str) -> String {
    match card.message {
        Some(_) => format!("{line} Send the message again to retry."),
        None => line.into(),
    }
}

fn started_too_late(run: &BotRun) -> bool {
    let started = run.started_at.as_deref().and_then(epoch_ms);
    started.is_some_and(|started| waited_ms(run, started) > MAX_WAIT_MS)
}

/// How long `run` had waited at `at_ms`; 0 when its time does not read.
fn waited_ms(run: &BotRun, at_ms: i64) -> i64 {
    epoch_ms(&run.queued_at).map_or(0, |queued| (at_ms - queued).max(0))
}

/// A wait in its largest whole unit: "1 minute", "5 hours", "2 days".
fn waited(ms: i64) -> String {
    let minutes = ms / 60_000;
    let (count, unit) = match minutes {
        0..60 => (minutes.max(1), "minute"),
        60..1_440 => (minutes / 60, "hour"),
        _ => (minutes / 1_440, "day"),
    };
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
#[path = "bots_run_state_tests.rs"]
mod tests;
