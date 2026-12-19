//! What a bot's Overview says about each trigger: its title, when it runs next, and the note on missed runs. Plain
//! functions; the page (`bots_overview.rs` in the pages crate) shows them.

use chrono::{DateTime, TimeZone};
use nexus_client::bot_triggers::{BotTrigger, TriggerKind};
use nexus_client::connector_reads::SlackChannel;

use crate::bot_cron::{Cron, stamp};
use crate::bot_schedule::ScheduleDraft;
use crate::bot_slack;

/// Under the triggers: what happens to runs Nexus could not start on time.
pub const MISSED_RUNS: &str = "If Nexus misses runs, while the bot is paused or Nexus is down, the latest missed one runs once. The others are skipped.";

/// A trigger's first line: a schedule in plain words, else what wakes the bot. A Slack channel shows by its name from
/// `channels` (the ones Nexus's Slack connector sees) when it is there, else as saved.
pub fn title(trigger: &BotTrigger, channels: &[SlackChannel]) -> String {
    let label = match trigger.kind {
        TriggerKind::Time => {
            return trigger
                .schedule
                .as_ref()
                .map(|schedule| {
                    let draft = ScheduleDraft::from_schedule(schedule);
                    draft
                        .check(usize::MAX)
                        .map(|cron| cron.words())
                        .unwrap_or_else(|_| schedule.cron.clone().unwrap_or_default())
                })
                .unwrap_or_else(|| "Schedule".into());
        }
        TriggerKind::Github => {
            return match trigger.filter.as_ref().and_then(crate::bot_github::read) {
                Some(watch) if watch.event.has_branch() && !watch.branch.is_empty() => {
                    format!("{} on {}", watch.event.label(), watch.branch)
                }
                Some(watch) => watch.event.label().into(),
                None => "A GitHub event".into(),
            };
        }
        TriggerKind::Slack => {
            return match trigger.filter.as_ref().and_then(bot_slack::read) {
                Some(watch) => bot_slack::title(&bot_slack::channel_label(&watch.channel, channels), watch.mentions),
                None => "A Slack message".into(),
            };
        }
        TriggerKind::Linear => "A Linear event",
        TriggerKind::Manual => "By hand",
        TriggerKind::Webhook => "A webhook call",
        TriggerKind::Mention => "An @-mention",
        TriggerKind::Unknown => "A trigger",
    };
    label.into()
}

/// When the trigger runs next, from `now` on this computer (`local_zone` is its IANA name): "Off" when it is off;
/// Gateway's `nextRunAt` when it sent one; else, for a schedule in this computer's zone or UTC, the next time its line
/// gives. Empty when none of these is known.
pub fn when<Tz: TimeZone>(trigger: &BotTrigger, now: &DateTime<Tz>, local_zone: &str) -> String {
    if !trigger.enabled {
        return "Off".into();
    }
    let here = now.naive_local();
    if let Some(at) = trigger
        .next_run_at
        .as_deref()
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
    {
        return format!("Next: {}", stamp(at.with_timezone(&now.timezone()).naive_local(), here));
    }
    let Some(schedule) = trigger.schedule.as_ref().filter(|_| trigger.kind == TriggerKind::Time) else {
        return String::new();
    };
    let (base, suffix) = match schedule.timezone.as_str() {
        zone if zone == local_zone => (here, ""),
        "UTC" => (now.naive_utc(), " UTC"),
        _ => return String::new(),
    };
    let draft = ScheduleDraft::from_schedule(schedule);
    let next = draft
        .line()
        .ok()
        .and_then(|line| Cron::parse(&line).ok())
        .and_then(|cron| cron.next_runs(base, 1).into_iter().next());
    next.map(|run| format!("Next: {}{suffix}", stamp(run, base)))
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "bot_trigger_rows_tests.rs"]
mod tests;
