//! Where a message to a bot stands, and the one line under it. A message is in one place: on the composer's queue until
//! the bot can take it, then in the chat. A finished run says nothing of itself: its answer is the end. No state and
//! no Gateway: the views call [`stand`].

use nexus_client::bot_sessions::{RunCard, RunReason, RunReasonCode};
use nexus_client::bots::{Bot, BotPauseReason, BotRun, BotRunStatus};
use nexus_desktop_services::model::epoch_ms;
use nexus_desktop_ui::format::{duration_hours_minutes, duration_precise, usd_rounded_cents};

use crate::bot_run_stops::not_started;

/// The longest a start normally takes: Gateway looks for queued runs every 30 seconds.
pub const SLOW_START_MS: i64 = 2 * 60_000;

/// The longest a run waits and still starts. Gateway ends an older one, because its message is out of date.
pub const MAX_WAIT_MS: i64 = 6 * 60 * 60_000;

/// Where a run's message shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// On the composer, "On queue".
    Queue,
    Chat,
    /// Nowhere: the person took it back before it started.
    Gone,
}

/// What the person can do about a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Act {
    TakeBack,
    SendAgain,
    /// Open the account list of the who-pays strip: the plan is used up on this one.
    SwitchAccount,
    /// Open Settings › Cloud: no computer of the person has the plan's sign-in.
    Connect,
    /// The budget refused it: run the bot on the person's Claude plan.
    UsePlan,
}

/// What happened to a run, or what it waits for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Note {
    /// It ended without an answer.
    pub trouble: bool,
    pub title: String,
    pub detail: Option<String>,
    pub act: Option<Act>,
}

/// The line under a run in the chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    None,
    /// Its machine or its agent starts.
    Starting,
    Working,
    Note(Note),
}

/// Where a run stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub place: Place,
    pub line: Line,
}

/// Where `card`'s run of `bot` stands at `now_ms`. `cards` are the chat's cards, newest first, this one too. `read`
/// says its session's steps show in the chat: an outcome line would then say the answer twice.
pub fn stand(bot: &Bot, card: &RunCard, cards: &[RunCard], read: bool, now_ms: i64) -> Standing {
    let run = &card.run;
    let outcome = run.outcome_line.clone().filter(|_| !read);
    let chat = |line| Standing {
        place: Place::Chat,
        line,
    };
    match run.status {
        BotRunStatus::Queued if held(bot) || !next(run, cards) => Standing {
            place: Place::Queue,
            line: Line::None,
        },
        BotRunStatus::Queued => chat(match card.reason.as_ref().and_then(waits_for) {
            Some(note) => Line::Note(note),
            None => starting(run, cards, now_ms),
        }),
        BotRunStatus::Running => chat(Line::Working),
        BotRunStatus::Failed | BotRunStatus::Expired => chat(Line::Note(match &card.reason {
            Some(reason) if reason.code == RunReasonCode::BudgetLimit => budget_limit(reason),
            _ => ended(card, outcome),
        })),
        BotRunStatus::NeedsDecision => chat(Line::Note(Note {
            trouble: false,
            title: "Needs your decision".into(),
            detail: outcome,
            act: None,
        })),
        BotRunStatus::Cancelled if run.started_at.is_none() => Standing {
            place: Place::Gone,
            line: Line::None,
        },
        BotRunStatus::Cancelled => chat(Line::Note(Note {
            trouble: false,
            title: "It was cancelled".into(),
            detail: outcome,
            act: None,
        })),
        BotRunStatus::Done | BotRunStatus::Unknown => chat(Line::None),
    }
}

/// What the composer's queue says over its rows while a pause holds `bot`'s runs.
pub fn hold_line(bot: &Bot) -> Option<&'static str> {
    held(bot).then(|| {
        if bot.paused_reason.is_some_and(BotPauseReason::by_hand) {
            "The bot is paused. These start when you resume it."
        } else {
            "The bot is paused. These start when the pause ends."
        }
    })
}

/// Whether nothing has started `run` for longer than a start takes.
pub fn overdue(run: &BotRun, now_ms: i64) -> bool {
    run.status == BotRunStatus::Queued && waited_ms(run, now_ms) >= SLOW_START_MS
}

/// Whether a pause holds `bot`'s queued runs. A quota pause stops new triggers only.
fn held(bot: &Bot) -> bool {
    bot.paused && bot.paused_reason != Some(BotPauseReason::Quota)
}

/// Whether `run` is the one the bot takes next: a bot runs one thing at a time, oldest first.
fn next(run: &BotRun, cards: &[RunCard]) -> bool {
    let busy = cards.iter().any(|card| card.run.status == BotRunStatus::Running);
    let oldest = cards.iter().rev().find(|card| card.run.status == BotRunStatus::Queued);
    !busy && oldest.is_none_or(|card| card.run.id == run.id)
}

/// When waiting run `run` could start: once it was sent, or once the run before it ended.
pub fn due_ms(run: &BotRun, cards: &[RunCard]) -> Option<i64> {
    let freed = cards.iter().filter_map(|card| ms(card.run.ended_at.as_deref())).max();
    ms(Some(&run.queued_at)).max(freed)
}

/// The line of the run the bot takes next.
fn starting(run: &BotRun, cards: &[RunCard], now_ms: i64) -> Line {
    let waited = due_ms(run, cards).map_or(0, |due| now_ms - due);
    if waited < SLOW_START_MS {
        return Line::Starting;
    }
    Line::Note(Note {
        trouble: false,
        title: format!("Not started yet · {}", duration_hours_minutes(waited)),
        detail: Some("It stays in line. You don't need to send it again.".into()),
        act: Some(Act::TakeBack),
    })
}

/// What a run the person's plan pays for waits for, as Gateway says on its card. None: it only waits its turn.
fn waits_for(reason: &RunReason) -> Option<Note> {
    let (title, detail, act) = match reason.code {
        RunReasonCode::PlanUsedUp => {
            let until = reason.until_ms.and_then(clock).map(|at| format!(" until {at}"));
            (
                format!("Your Claude plan is used up{}", until.unwrap_or_default()),
                Some("This starts then, or now on another account."),
                Some(Act::SwitchAccount),
            )
        }
        RunReasonCode::NoPlan => (
            "Connect your Claude plan to start this".into(),
            Some("Or change who pays in the gauge."),
            Some(Act::Connect),
        ),
        // The computer with the sign-in is off: it starts when that computer is back, with nothing to do here.
        RunReasonCode::WaitingForComputer => ("Waiting for your computer".into(), None, None),
        // A run that ended says these in its own note; a queued run never carries them.
        RunReasonCode::BudgetLimit
        | RunReasonCode::CloudUnavailable
        | RunReasonCode::StartFailed
        | RunReasonCode::Unknown => return None,
    };
    Some(Note {
        trouble: false,
        title,
        detail: detail.map(String::from),
        act,
    })
}

/// A run the budget refused. One note: the run's own error says the same (`run_blocks` drops it).
fn budget_limit(reason: &RunReason) -> Note {
    let limit = reason
        .limit_micros
        .filter(|_| reason.level.as_deref().is_none_or(|level| level == "person"))
        .map(|micros| format!("Your limit is {} a month.", usd_rounded_cents(micros as f64 / 1e6)));
    Note {
        trouble: true,
        title: "You've reached your monthly limit".into(),
        detail: Some(limit.unwrap_or_else(|| "A Nexus budget refused this run.".into())),
        act: Some(Act::UsePlan),
    }
}

/// `ms` as this computer's clock shows it: "15:50".
fn clock(ms: i64) -> Option<String> {
    let at = chrono::DateTime::from_timestamp_millis(ms)?;
    Some(at.with_timezone(&chrono::Local).format("%H:%M").to_string())
}

/// What a run that failed or expired says. A trigger's run has no message to send again.
fn ended(card: &RunCard, outcome: Option<String>) -> Note {
    let run = &card.run;
    let started = ms(run.started_at.as_deref());
    // An older Gateway took a run that had waited too long only to end it.
    let late = started.is_some_and(|at| waited_ms(run, at) > MAX_WAIT_MS);
    let (title, detail) = if let Some((title, detail)) = not_started(card) {
        (title, Some(detail))
    } else if late {
        ("It did not start".into(), Some("It waited more than 6 hours.".into()))
    } else {
        let worked = started.zip(ms(run.ended_at.as_deref())).map(|(from, to)| to - from);
        let after = worked
            .and_then(|ms| u64::try_from(ms).ok())
            .map(|ms| format!("After {}.", duration_precise(ms)));
        ("It stopped before it could answer".into(), outcome.or(after))
    };
    Note {
        trouble: true,
        title,
        detail,
        act: card.message.is_some().then_some(Act::SendAgain),
    }
}

fn ms(time: Option<&str>) -> Option<i64> {
    time.and_then(epoch_ms)
}

/// How long `run` had waited at `at_ms`; 0 when its time does not read.
fn waited_ms(run: &BotRun, at_ms: i64) -> i64 {
    epoch_ms(&run.queued_at).map_or(0, |queued| (at_ms - queued).max(0))
}

#[cfg(test)]
#[path = "bots_run_state_tests.rs"]
mod tests;
