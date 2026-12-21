//! Why a bot run ended without starting, in words that History and the chat share. Gateway's card reason wins: a
//! machine Nexus's cloud account refused (`cloud_unavailable`), or a last attempt that did not start
//! (`start_failed`). Without one, the run itself tells the cases apart: a run that never left the queue waited too
//! long, and one that attempts took but never started used them up.

use nexus_client::bot_sessions::{RunCard, RunReasonCode};
use nexus_client::bots::BotRunStatus;

/// Why `card`'s run did not start: a title and the line under it. None for a run that started, or that ended for
/// another reason.
pub fn not_started(card: &RunCard) -> Option<(String, String)> {
    let run = &card.run;
    let tries = run.attempt.max(1);
    match card
        .reason
        .as_ref()
        .map(|reason| (reason.code, reason.error_code.as_deref()))
    {
        Some((RunReasonCode::CloudUnavailable, _)) => Some((
            "It couldn't start".into(),
            "Cloud machines aren't available right now.".into(),
        )),
        Some((RunReasonCode::StartFailed, code)) => {
            Some(("It did not start".into(), format!("{} {}", cause(code), tried(tries))))
        }
        _ if run.status != BotRunStatus::Expired || run.started_at.is_some() => None,
        // Gateway expires a run still queued after 6 hours, before any attempt took it.
        _ if run.attempt == 0 => Some(("It did not start".into(), "It waited more than 6 hours.".into())),
        // An attempt took it, and none of them started a session.
        _ => Some(("It did not start".into(), tried(tries))),
    }
}

/// What a start's error code means, as one sentence.
fn cause(code: Option<&str>) -> &'static str {
    match code {
        Some("cloud_capacity") => "No cloud machine was free.",
        Some("cloud_busy") => "The cloud was busy starting machines.",
        _ => "The cloud provider failed.",
    }
}

fn tried(tries: u32) -> String {
    match tries {
        1 => "It tried once.".into(),
        n => format!("It tried {n} times."),
    }
}

#[cfg(test)]
#[path = "bot_run_stops_tests.rs"]
mod tests;
