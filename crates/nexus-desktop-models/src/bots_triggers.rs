//! "When it runs", in New bot and in a bot's Overview: a trigger as the person sets it in the trigger form, the
//! requests it saves (`POST /v1/bots/{id}/triggers`), and the two lines its row shows in New bot. Messaging a bot
//! always works, so a bot may have no trigger at all. A GitHub trigger on several repositories saves one request per
//! repository ([`crate::bot_github`]). A Slack trigger names its channel by id ([`crate::bot_slack`]); a Linear trigger
//! wakes on a new or changed issue, or a comment ([`crate::bot_linear`]).
//!
//! The Add menu offers only kinds that can run. Gateway takes no webhook calls, so it offers no webhook; a mention and
//! a run by hand are never triggers to add ([`crate::bot_trigger_edit::never_line`] says so under old ones).

use nexus_client::bot_triggers::{BotTriggerRequest, TriggerKind};

pub use crate::bot_github::GithubEvent;
use crate::bot_github::{filter, repos_line};
use crate::bot_linear;
pub use crate::bot_linear::LinearEvent;
use crate::bot_schedule::{RUNS_PER_HOUR, ScheduleDraft};
use crate::bot_slack;

/// The kinds the Add menu offers, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddKind {
    Schedule,
    Github,
    Slack,
    Linear,
}

impl AddKind {
    pub const ALL: [AddKind; 4] = [AddKind::Schedule, AddKind::Github, AddKind::Slack, AddKind::Linear];

    pub fn label(self) -> &'static str {
        match self {
            AddKind::Schedule => "Schedule",
            AddKind::Github => "GitHub event",
            AddKind::Slack => "Slack channel",
            AddKind::Linear => "Linear",
        }
    }

    /// The menu row's second line. GitHub's names the four events Gateway records.
    pub fn detail(self) -> &'static str {
        match self {
            AddKind::Schedule => "Presets or a cron line",
            AddKind::Github => "Check, push, comment, review",
            AddKind::Slack => "A message or an @-mention",
            AddKind::Linear => "An issue or a comment",
        }
    }
}

/// One trigger as set in its sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerDraft {
    Schedule {
        /// Its editor's state, time zone included.
        schedule: ScheduleDraft,
        prompt: String,
    },
    Github {
        event: GithubEvent,
        /// Empty: any branch. Only an event that has a branch uses it.
        branch: String,
        /// The repositories picked, as `owner/name`. Empty: every repository the bot works in.
        repos: Vec<String>,
        prompt: String,
    },
    Slack {
        /// Slack's id for the channel picked; empty until one is.
        channel: String,
        /// Its name, for the row.
        name: String,
        /// Only the @-mentions of the bot, not every message.
        mentions: bool,
        prompt: String,
    },
    Linear {
        event: LinearEvent,
        /// Linear's id for the team; empty for every team. A comment names none.
        team: String,
        /// Its name, for the row.
        team_name: String,
        prompt: String,
    },
}

/// Why a sheet can't add its trigger yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerError {
    NoPrompt,
    /// The schedule editor says what to fix ([`crate::bot_schedule::ScheduleError`]).
    BadSchedule,
    NoChannel,
}

impl TriggerError {
    pub fn line(self) -> &'static str {
        match self {
            TriggerError::NoPrompt => "Say what it should do when this happens.",
            TriggerError::BadSchedule => "Fix the schedule first.",
            TriggerError::NoChannel => "Pick the channel.",
        }
    }
}

/// `09:00` → (9, 0).
pub fn parse_time(text: &str) -> Option<(u8, u8)> {
    let (hours, minutes) = text.trim().split_once(':')?;
    let hours: u8 = hours.trim().parse().ok()?;
    let minutes: u8 = minutes.trim().parse().ok()?;
    (hours < 24 && minutes < 60 && text.trim().len() <= 5).then_some((hours, minutes))
}

impl TriggerDraft {
    pub fn empty(kind: AddKind) -> Self {
        match kind {
            AddKind::Schedule => TriggerDraft::Schedule {
                schedule: ScheduleDraft::new("UTC"),
                prompt: String::new(),
            },
            AddKind::Github => TriggerDraft::Github {
                event: GithubEvent::default(),
                branch: "main".into(),
                repos: Vec::new(),
                prompt: String::new(),
            },
            AddKind::Slack => TriggerDraft::Slack {
                channel: String::new(),
                name: String::new(),
                mentions: false,
                prompt: String::new(),
            },
            AddKind::Linear => TriggerDraft::Linear {
                event: LinearEvent::default(),
                team: String::new(),
                team_name: String::new(),
                prompt: String::new(),
            },
        }
    }

    pub fn kind(&self) -> AddKind {
        match self {
            TriggerDraft::Schedule { .. } => AddKind::Schedule,
            TriggerDraft::Github { .. } => AddKind::Github,
            TriggerDraft::Slack { .. } => AddKind::Slack,
            TriggerDraft::Linear { .. } => AddKind::Linear,
        }
    }

    pub fn prompt(&self) -> &str {
        match self {
            TriggerDraft::Schedule { prompt, .. }
            | TriggerDraft::Github { prompt, .. }
            | TriggerDraft::Slack { prompt, .. }
            | TriggerDraft::Linear { prompt, .. } => prompt,
        }
    }

    /// [`TriggerDraft::requests_at`] for a new bot, whose schedules may run [`RUNS_PER_HOUR`] times an hour.
    pub fn requests(&self, every: &[String]) -> Result<Vec<BotTriggerRequest>, TriggerError> {
        self.requests_at(every, RUNS_PER_HOUR)
    }

    /// The requests to save, or the one thing to fix. A schedule carries its own time zone, and may run at most `cap`
    /// times an hour (the bot's runs an hour). A GitHub trigger saves one request per repository: the ones picked,
    /// else `every` (the repositories of the projects the bot works in), else one for any repository.
    pub fn requests_at(&self, every: &[String], cap: usize) -> Result<Vec<BotTriggerRequest>, TriggerError> {
        let prompt = self.prompt().trim();
        if prompt.is_empty() {
            return Err(TriggerError::NoPrompt);
        }
        let base = |kind| BotTriggerRequest {
            kind,
            prompt: prompt.into(),
            ..Default::default()
        };
        Ok(match self {
            TriggerDraft::Schedule { schedule, .. } => vec![BotTriggerRequest {
                schedule: Some(schedule.schedule(cap).map_err(|_| TriggerError::BadSchedule)?),
                ..base(TriggerKind::Time)
            }],
            TriggerDraft::Github {
                event, branch, repos, ..
            } => {
                let repos = if repos.is_empty() { every } else { repos };
                let one = |repo: Option<&str>| BotTriggerRequest {
                    filter: Some(filter(*event, branch, repo)),
                    ..base(TriggerKind::Github)
                };
                if repos.is_empty() {
                    vec![one(None)]
                } else {
                    repos.iter().map(|repo| one(Some(repo))).collect()
                }
            }
            TriggerDraft::Slack { channel, mentions, .. } => {
                if channel.trim().is_empty() {
                    return Err(TriggerError::NoChannel);
                }
                vec![BotTriggerRequest {
                    filter: Some(bot_slack::filter(channel, *mentions)),
                    ..base(TriggerKind::Slack)
                }]
            }
            TriggerDraft::Linear { event, team, .. } => vec![BotTriggerRequest {
                filter: Some(bot_linear::filter(*event, team)),
                ..base(TriggerKind::Linear)
            }],
        })
    }

    /// The row's first line: when it runs.
    pub fn title(&self) -> String {
        match self {
            TriggerDraft::Schedule { schedule, .. } => schedule
                .check(RUNS_PER_HOUR)
                .map(|cron| cron.words())
                .unwrap_or_else(|_| schedule.line().unwrap_or_default()),
            TriggerDraft::Github { event, branch, .. } if branch.trim().is_empty() || !event.has_branch() => {
                event.label().into()
            }
            TriggerDraft::Github { event, branch, .. } => format!("{} on {}", event.label(), branch.trim()),
            TriggerDraft::Slack {
                channel,
                name,
                mentions,
                ..
            } => {
                let shown = if name.is_empty() { channel } else { name };
                bot_slack::title(&format!("#{shown}"), *mentions)
            }
            TriggerDraft::Linear {
                event, team, team_name, ..
            } => bot_linear::title(*event, if team_name.is_empty() { team } else { team_name }),
        }
    }

    /// The row's second line: the kind, and what it does.
    pub fn detail(&self) -> String {
        let what = self.prompt().trim();
        match self {
            TriggerDraft::Github { repos, .. } if !repos.is_empty() => {
                format!("GitHub · {} · {what}", repos_line(repos))
            }
            TriggerDraft::Schedule { schedule, .. } => format!("Schedule · {} · {what}", schedule.timezone),
            _ => format!("{} · {what}", self.kind().label().split(' ').next().unwrap_or_default()),
        }
    }
}

#[cfg(test)]
#[path = "bots_triggers_tests.rs"]
mod tests;
