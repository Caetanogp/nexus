//! The New bot form's "When it runs": a trigger as the person sets it in its small sheet, the request it saves
//! (`POST /v1/bots/{id}/triggers`), and the two lines its row shows. Messaging a bot always works, so a bot may have
//! no trigger at all.

use nexus_client::bot_triggers::{BotTriggerRequest, TriggerKind, TriggerSchedule};
use serde_json::json;

/// The kinds the Add menu offers, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddKind {
    Schedule,
    Github,
    Slack,
    Webhook,
}

impl AddKind {
    pub const ALL: [AddKind; 4] = [AddKind::Schedule, AddKind::Github, AddKind::Slack, AddKind::Webhook];

    pub fn label(self) -> &'static str {
        match self {
            AddKind::Schedule => "Schedule",
            AddKind::Github => "GitHub event",
            AddKind::Slack => "Slack channel",
            AddKind::Webhook => "Webhook",
        }
    }

    /// The menu row's second line.
    pub fn detail(self) -> &'static str {
        match self {
            AddKind::Schedule => "Every day, weekdays, every hour",
            AddKind::Github => "PR, check, issue, push",
            AddKind::Slack => "New message in a channel",
            AddKind::Webhook => "A URL that wakes it",
        }
    }
}

/// How often a schedule runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Every {
    #[default]
    Weekdays,
    Day,
    Hour,
}

impl Every {
    pub const ALL: [Every; 3] = [Every::Weekdays, Every::Day, Every::Hour];

    pub fn label(self) -> &'static str {
        match self {
            Every::Weekdays => "Weekdays",
            Every::Day => "Every day",
            Every::Hour => "Every hour",
        }
    }
}

/// The GitHub events the sheet offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GithubEvent {
    #[default]
    CheckFails,
    PullRequest,
    Issue,
    Push,
}

impl GithubEvent {
    pub const ALL: [GithubEvent; 4] = [
        GithubEvent::CheckFails,
        GithubEvent::PullRequest,
        GithubEvent::Issue,
        GithubEvent::Push,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GithubEvent::CheckFails => "A check fails",
            GithubEvent::PullRequest => "A PR opens",
            GithubEvent::Issue => "An issue opens",
            GithubEvent::Push => "A push",
        }
    }

    /// GitHub's webhook event and action.
    fn wire(self) -> (&'static str, Option<&'static str>) {
        match self {
            GithubEvent::CheckFails => ("check_run", Some("failure")),
            GithubEvent::PullRequest => ("pull_request", Some("opened")),
            GithubEvent::Issue => ("issues", Some("opened")),
            GithubEvent::Push => ("push", None),
        }
    }
}

/// One trigger as set in its sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerDraft {
    Schedule {
        every: Every,
        /// `HH:MM`, on this computer's clock; unused for [`Every::Hour`].
        at: String,
        prompt: String,
    },
    Github {
        event: GithubEvent,
        /// Empty: any branch.
        branch: String,
        /// Comma-separated; empty: every repository the bot works in.
        repos: String,
        prompt: String,
    },
    Slack {
        channel: String,
        prompt: String,
    },
    Webhook {
        prompt: String,
    },
}

/// Why a sheet can't add its trigger yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerError {
    NoPrompt,
    BadTime,
    NoChannel,
}

impl TriggerError {
    pub fn line(self) -> &'static str {
        match self {
            TriggerError::NoPrompt => "Say what it should do when this happens.",
            TriggerError::BadTime => "Write the time as 09:00.",
            TriggerError::NoChannel => "Name the channel.",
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

fn list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(String::from)
        .collect()
}

impl TriggerDraft {
    pub fn empty(kind: AddKind) -> Self {
        match kind {
            AddKind::Schedule => TriggerDraft::Schedule {
                every: Every::default(),
                at: "09:00".into(),
                prompt: String::new(),
            },
            AddKind::Github => TriggerDraft::Github {
                event: GithubEvent::default(),
                branch: "main".into(),
                repos: String::new(),
                prompt: String::new(),
            },
            AddKind::Slack => TriggerDraft::Slack {
                channel: String::new(),
                prompt: String::new(),
            },
            AddKind::Webhook => TriggerDraft::Webhook { prompt: String::new() },
        }
    }

    pub fn kind(&self) -> AddKind {
        match self {
            TriggerDraft::Schedule { .. } => AddKind::Schedule,
            TriggerDraft::Github { .. } => AddKind::Github,
            TriggerDraft::Slack { .. } => AddKind::Slack,
            TriggerDraft::Webhook { .. } => AddKind::Webhook,
        }
    }

    pub fn prompt(&self) -> &str {
        match self {
            TriggerDraft::Schedule { prompt, .. }
            | TriggerDraft::Github { prompt, .. }
            | TriggerDraft::Slack { prompt, .. }
            | TriggerDraft::Webhook { prompt } => prompt,
        }
    }

    /// The request to save, on the clock of `timezone` (an IANA name), or the one thing to fix.
    pub fn request(&self, timezone: &str) -> Result<BotTriggerRequest, TriggerError> {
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
            TriggerDraft::Schedule { every, at, .. } => {
                let schedule = match every {
                    Every::Hour => TriggerSchedule {
                        every_seconds: Some(3600),
                        cron: None,
                        timezone: timezone.into(),
                    },
                    Every::Day | Every::Weekdays => {
                        let (hours, minutes) = parse_time(at).ok_or(TriggerError::BadTime)?;
                        let days = if *every == Every::Weekdays { "1-5" } else { "*" };
                        TriggerSchedule {
                            every_seconds: None,
                            cron: Some(format!("{minutes} {hours} * * {days}")),
                            timezone: timezone.into(),
                        }
                    }
                };
                BotTriggerRequest {
                    schedule: Some(schedule),
                    ..base(TriggerKind::Time)
                }
            }
            TriggerDraft::Github {
                event, branch, repos, ..
            } => {
                let (name, action) = event.wire();
                let mut filter = json!({ "event": name });
                if let Some(action) = action {
                    filter["action"] = json!(action);
                }
                if !branch.trim().is_empty() {
                    filter["branch"] = json!(branch.trim());
                }
                let repos = list(repos);
                if !repos.is_empty() {
                    filter["repositories"] = json!(repos);
                }
                BotTriggerRequest {
                    filter: Some(filter),
                    ..base(TriggerKind::Github)
                }
            }
            TriggerDraft::Slack { channel, .. } => {
                let channel = channel.trim().trim_start_matches('#');
                if channel.is_empty() {
                    return Err(TriggerError::NoChannel);
                }
                BotTriggerRequest {
                    filter: Some(json!({ "channel": channel })),
                    ..base(TriggerKind::Slack)
                }
            }
            TriggerDraft::Webhook { .. } => base(TriggerKind::Webhook),
        })
    }

    /// The row's first line: when it runs.
    pub fn title(&self) -> String {
        match self {
            TriggerDraft::Schedule { every: Every::Hour, .. } => "Every hour".into(),
            TriggerDraft::Schedule { every, at, .. } => format!("{} at {}", every.label(), at.trim()),
            TriggerDraft::Github { event, branch, .. } if branch.trim().is_empty() => event.label().into(),
            TriggerDraft::Github { event, branch, .. } => format!("{} on {}", event.label(), branch.trim()),
            TriggerDraft::Slack { channel, .. } => {
                format!("A message in #{}", channel.trim().trim_start_matches('#'))
            }
            TriggerDraft::Webhook { .. } => "A webhook call".into(),
        }
    }

    /// The row's second line: the kind, and what it does.
    pub fn detail(&self) -> String {
        let what = self.prompt().trim();
        match self {
            TriggerDraft::Github { repos, .. } if !list(repos).is_empty() => {
                format!("GitHub · {} · {what}", list(repos).join(", "))
            }
            // Gateway's trigger answer has no URL or secret yet, so promise none (`bot_new.rs` says so too).
            TriggerDraft::Webhook { .. } => format!("Webhook · no URL yet · {what}"),
            _ => format!("{} · {what}", self.kind().label().split(' ').next().unwrap_or_default()),
        }
    }
}

#[cfg(test)]
#[path = "bots_triggers_tests.rs"]
mod tests;
